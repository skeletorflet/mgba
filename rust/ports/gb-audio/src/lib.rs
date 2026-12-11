#![forbid(unsafe_code)]
//! Rust port of mGBA's GB audio unit, from `src/gb/audio.c`.
//!
//! This owns the PSG: the two square channels with their sweep, envelope and length units, the
//! wave channel with its wave RAM and window, the noise channel with its LFSR, the frame
//! sequencer, NR register handling and sample generation (including the output filter).
//!
//! The machine around it is [`AudioHost`]: the IO page, the timing scheduler's sample event,
//! the audio ring buffer, the stream callbacks and the sync/interrupt hooks. Everything that
//! belongs to the audio hardware lives in [`Audio`], and every arithmetic operation is written
//! to match the C original bit for bit.
//!
//! Register access mirrors the audio half of `src/gb/io.c` (the enable gating, the stored raw
//! value and the read masks) in [`Audio::write_register`] and [`Audio::read_register`], so a
//! caller can wire these straight into the IO page.

/// `GB_MAX_SAMPLES`: frames produced per sample event.
pub const GB_MAX_SAMPLES: usize = 32;
/// `GB_AUDIO_VOLUME_MAX`.
pub const GB_AUDIO_VOLUME_MAX: i32 = 0x100;
/// `DMG_SM83_FREQUENCY`, the GB clock.
pub const DMG_SM83_FREQUENCY: i32 = 0x40_0000;
/// `SAMPLE_INTERVAL` in `gb/audio.c`.
pub const SAMPLE_INTERVAL: i32 = 32;

const AUDIO_BUFFER_SAMPLES: usize = 0x4000;
const FILTER: i32 = 65368;

/// `GB_REG_NR10`.
pub const GB_REG_NR10: u8 = 0x10;
/// `GB_REG_NR11`.
pub const GB_REG_NR11: u8 = 0x11;
/// `GB_REG_NR12`.
pub const GB_REG_NR12: u8 = 0x12;
/// `GB_REG_NR13`.
pub const GB_REG_NR13: u8 = 0x13;
/// `GB_REG_NR14`.
pub const GB_REG_NR14: u8 = 0x14;
/// `GB_REG_NR21`.
pub const GB_REG_NR21: u8 = 0x16;
/// `GB_REG_NR22`.
pub const GB_REG_NR22: u8 = 0x17;
/// `GB_REG_NR23`.
pub const GB_REG_NR23: u8 = 0x18;
/// `GB_REG_NR24`.
pub const GB_REG_NR24: u8 = 0x19;
/// `GB_REG_NR30`.
pub const GB_REG_NR30: u8 = 0x1A;
/// `GB_REG_NR31`.
pub const GB_REG_NR31: u8 = 0x1B;
/// `GB_REG_NR32`.
pub const GB_REG_NR32: u8 = 0x1C;
/// `GB_REG_NR33`.
pub const GB_REG_NR33: u8 = 0x1D;
/// `GB_REG_NR34`.
pub const GB_REG_NR34: u8 = 0x1E;
/// `GB_REG_NR41`.
pub const GB_REG_NR41: u8 = 0x20;
/// `GB_REG_NR42`.
pub const GB_REG_NR42: u8 = 0x21;
/// `GB_REG_NR43`.
pub const GB_REG_NR43: u8 = 0x22;
/// `GB_REG_NR44`.
pub const GB_REG_NR44: u8 = 0x23;
/// `GB_REG_NR50`.
pub const GB_REG_NR50: u8 = 0x24;
/// `GB_REG_NR51`.
pub const GB_REG_NR51: u8 = 0x25;
/// `GB_REG_NR52`.
pub const GB_REG_NR52: u8 = 0x26;
/// `GB_REG_WAVE_0`.
pub const GB_REG_WAVE_0: u8 = 0x30;
/// `GB_REG_WAVE_F`.
pub const GB_REG_WAVE_F: u8 = 0x3F;
/// `GB_REG_PCM12`.
pub const GB_REG_PCM12: u8 = 0x76;
/// `GB_REG_PCM34`.
pub const GB_REG_PCM34: u8 = 0x77;

/// `GB_MODEL_SGB`.
pub const GB_MODEL_SGB: u32 = 0x20;
/// `GB_MODEL_CGB`.
pub const GB_MODEL_CGB: u32 = 0x80;

/// A stereo output frame, laid out like `struct mStereoSample`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StereoSample {
    pub left: i16,
    pub right: i16,
}

impl StereoSample {
    #[must_use]
    pub const fn new(left: i16, right: i16) -> Self {
        Self { left, right }
    }
}

/// `enum GBAudioStyle`. `GB_AUDIO_MGB` is an alias of `GB_AUDIO_DMG` in the C original.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioStyle {
    #[default]
    Dmg,
    Cgb,
    Agb,
    Gba,
}

impl AudioStyle {
    /// `timingFactor` as set by `GBAudioInit`.
    #[must_use]
    pub const fn timing_factor(self) -> i32 {
        match self {
            Self::Gba => 4,
            Self::Dmg | Self::Cgb | Self::Agb => 2,
        }
    }
}

/// The audio timing event. Only the sample event is used by a GB build; the frame sequencer is
/// driven by the timer unit through [`Audio::update_frame`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioEvent {
    Sample,
}

impl AudioEvent {
    /// `GBAudioInit` event priority.
    #[must_use]
    pub const fn priority(self) -> u32 {
        match self {
            Self::Sample => 0x18,
        }
    }
}

/// Emulator services used by the audio hardware.
///
/// Implementors follow mGBA's `mTiming` semantics: `schedule_sample` inserts the pending event
/// relative to [`AudioHost::current_time`], and the caller invokes
/// [`Audio::on_sample_event`] from its scheduler without holding any borrow of the audio state.
///
/// `read_io`/`write_io` are the raw `memory.io` page (NR52 lives at [`GB_REG_NR52`]); the
/// register-level masking and enable gating lives in [`Audio::write_register`] /
/// [`Audio::read_register`].
pub trait AudioHost {
    /// `mTimingCurrentTime`.
    fn current_time(&self) -> i32;
    /// `mTimingSchedule(timing, &sampleEvent, cycles)`.
    fn schedule_sample(&mut self, cycles: i32);
    /// `mTimingDeschedule(timing, &sampleEvent)`.
    fn deschedule_sample(&mut self);

    /// Direct read of `memory.io[register]`.
    fn read_io(&self, register: u8) -> u8;
    /// Direct write of `memory.io[register]`.
    fn write_io(&mut self, register: u8, value: u8);

    /// `GB::model`.
    fn model(&self) -> u32;
    /// `GB::doubleSpeed` (0 or 1).
    fn double_speed(&self) -> u32;
    /// `GB::timer.internalDiv`.
    fn timer_internal_div(&self) -> u32;

    /// Append produced frames to the core audio buffer (`mAudioBufferWrite`).
    fn push_audio(&mut self, samples: &[StereoSample]);
    /// Clear the core audio buffer (`mAudioBufferClear`, from `GBAudioReset`).
    fn clear_audio_buffer(&mut self);
    /// Frames currently queued in the core audio buffer (`mAudioBufferAvailable`).
    fn audio_buffer_available(&self) -> usize;

    /// `mCoreSyncLockAudio`.
    fn lock_audio(&mut self) {}
    /// `mCoreSyncConsumeAudio`.
    fn consume_audio(&mut self) {}
    /// Whether `GB::stream` is attached.
    fn has_stream(&self) -> bool {
        false
    }
    /// Whether the attached stream implements `postAudioFrame`.
    fn posts_audio_frame(&self) -> bool {
        false
    }
    /// Whether the attached stream implements `postAudioBuffer`.
    fn posts_audio_buffer(&self) -> bool {
        false
    }
    /// `mAVStream::postAudioFrame`.
    fn post_audio_frame(&mut self, _left: i16, _right: i16) {}
    /// `mAVStream::postAudioBuffer`.
    fn post_audio_buffer(&mut self, _available: usize) {}
    /// `mCoreSyncProduceAudio`; `false` means the audio thread was interrupted.
    fn produce_audio(&mut self) -> bool {
        true
    }
    /// `GBInterrupt`.
    fn interrupt(&mut self) {}
}

/// Extract `size` bits starting at `start` from a `u8`.
#[must_use]
pub const fn field_u8(value: u8, start: u32, size: u32) -> i32 {
    ((value >> start) & ((1u8 << size) - 1)) as i32
}

/// Extract one bit from a `u8`.
#[must_use]
pub const fn bit_u8(value: u8, bit: u32) -> bool {
    (value >> bit) & 1 != 0
}

/// Extract one bit from a `u16`.
#[must_use]
pub const fn bit_u16(value: u16, bit: u32) -> bool {
    (value >> bit) & 1 != 0
}

/// `_registerMask` entries for the audio registers, used by `GBIORead`.
#[must_use]
const fn register_mask(register: u8) -> u8 {
    match register {
        GB_REG_NR10 => 0x80,
        GB_REG_NR11 | GB_REG_NR21 => 0x3F,
        GB_REG_NR12 | GB_REG_NR22 | GB_REG_NR42 | GB_REG_NR43 | GB_REG_NR50 | GB_REG_NR51 => 0,
        GB_REG_NR13 | GB_REG_NR23 | GB_REG_NR31 | GB_REG_NR33 | GB_REG_NR41 => 0xFF,
        GB_REG_NR14 | GB_REG_NR24 | GB_REG_NR34 | GB_REG_NR44 => 0xBF,
        GB_REG_NR30 => 0x7F,
        GB_REG_NR32 => 0x9F,
        GB_REG_NR52 => 0x70,
        _ => 0,
    }
}

#[inline]
fn nr52_and<H: AudioHost>(host: &mut H, mask: u8) {
    let value = host.read_io(GB_REG_NR52) & mask;
    host.write_io(GB_REG_NR52, value);
}

#[inline]
fn nr52_or<H: AudioHost>(host: &mut H, bits: u8) {
    let value = host.read_io(GB_REG_NR52) | bits;
    host.write_io(GB_REG_NR52, value);
}

/// `struct GBAudioEnvelope`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Envelope {
    pub length: i32,
    pub duty: i32,
    pub step_time: i32,
    pub initial_volume: i32,
    pub current_volume: i32,
    pub direction: bool,
    pub dead: i32,
    pub next_step: i32,
}

/// `struct GBAudioSquareControl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SquareControl {
    pub frequency: i32,
    pub length: i32,
    pub stop: bool,
}

/// `struct GBAudioSweep`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sweep {
    pub shift: i32,
    pub time: i32,
    pub step: i32,
    pub direction: bool,
    pub enable: bool,
    pub occurred: bool,
    pub real_frequency: i32,
}

/// `struct GBAudioSquareChannel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SquareChannel {
    pub sweep: Sweep,
    pub envelope: Envelope,
    pub control: SquareControl,
    pub last_update: i32,
    pub index: u8,
    pub sample: i8,
}

/// `struct GBAudioWaveChannel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaveChannel {
    pub size: bool,
    pub bank: bool,
    pub enable: bool,
    pub sample: i8,
    pub length: u32,
    pub volume: i32,
    pub rate: i32,
    pub stop: bool,
    pub window: i32,
    pub readable: bool,
    pub wavedata32: [u32; 8],
    pub next_update: i32,
}

impl WaveChannel {
    /// Little-endian view of the `wavedata8` union member (`uint8_t` semantics).
    #[must_use]
    pub fn wave_byte(&self, index: usize) -> u8 {
        let word = self.wavedata32[index >> 2];
        (word >> ((index & 3) * 8)) as u8
    }

    /// Write one byte of the `wavedata8` union member.
    pub fn set_wave_byte(&mut self, index: usize, value: u8) {
        let shift = (index & 3) * 8;
        let word = self.wavedata32[index >> 2] & !(0xFFu32 << shift);
        self.wavedata32[index >> 2] = word | (u32::from(value) << shift);
    }
}

/// `struct GBAudioNoiseChannel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoiseChannel {
    pub envelope: Envelope,
    pub ratio: i32,
    pub frequency: i32,
    pub power: bool,
    pub stop: bool,
    pub length: i32,
    pub lfsr: u32,
    pub n_samples: i32,
    pub samples: i32,
    pub last_event: u32,
    pub sample: i8,
}

/// The PSG state (`struct GBAudio`).
///
/// The `p`, `timing`, `nr52` and audio-buffer members of the C struct are provided by the host
/// in this port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audio {
    pub ch1: SquareChannel,
    pub ch2: SquareChannel,
    pub ch3: WaveChannel,
    pub ch4: NoiseChannel,

    pub volume_right: u8,
    pub volume_left: u8,
    pub ch1_right: bool,
    pub ch2_right: bool,
    pub ch3_right: bool,
    pub ch4_right: bool,
    pub ch1_left: bool,
    pub ch2_left: bool,
    pub ch3_left: bool,
    pub ch4_left: bool,

    pub playing_ch1: bool,
    pub playing_ch2: bool,
    pub playing_ch3: bool,
    pub playing_ch4: bool,

    pub frame: i32,
    pub skip_frame: bool,

    pub sample_interval: i32,
    pub last_sample: i32,
    pub sample_index: i32,
    pub cap_left: i32,
    pub cap_right: i32,
    pub current_samples: [StereoSample; GB_MAX_SAMPLES],
    pub enable: bool,

    pub samples: usize,
    pub force_disable_ch: [bool; 4],
    pub master_volume: i32,

    pub style: AudioStyle,
    pub timing_factor: i32,
}

impl Audio {
    /// `GBAudioInit`. Like the C original this does not reset the channel state; call
    /// [`Audio::reset`].
    #[must_use]
    pub fn new(samples: usize, style: AudioStyle) -> Self {
        Self {
            ch1: SquareChannel::default(),
            ch2: SquareChannel::default(),
            ch3: WaveChannel::default(),
            ch4: NoiseChannel::default(),
            volume_right: 0,
            volume_left: 0,
            ch1_right: false,
            ch2_right: false,
            ch3_right: false,
            ch4_right: false,
            ch1_left: false,
            ch2_left: false,
            ch3_left: false,
            ch4_left: false,
            playing_ch1: false,
            playing_ch2: false,
            playing_ch3: false,
            playing_ch4: false,
            frame: 0,
            skip_frame: false,
            sample_interval: 0,
            last_sample: 0,
            sample_index: 0,
            cap_left: 0,
            cap_right: 0,
            current_samples: [StereoSample::default(); GB_MAX_SAMPLES],
            enable: false,
            samples,
            force_disable_ch: [false; 4],
            master_volume: GB_AUDIO_VOLUME_MAX,
            style,
            timing_factor: style.timing_factor(),
        }
    }

    /// `GBAudioReset`.
    ///
    /// The C reset deschedules the sample event and, for every style except GBA, schedules it
    /// immediately. It leaves the NR50/NR51 mixing fields and the per-channel force-disable
    /// flags untouched.
    pub fn reset<H: AudioHost>(&mut self, host: &mut H) {
        host.deschedule_sample();
        if self.style != AudioStyle::Gba {
            host.schedule_sample(0);
        }
        self.ch1 = SquareChannel {
            sweep: Sweep {
                time: 8,
                ..Sweep::default()
            },
            envelope: Envelope {
                dead: 2,
                ..Envelope::default()
            },
            ..SquareChannel::default()
        };
        self.ch2 = SquareChannel {
            envelope: Envelope {
                dead: 2,
                ..Envelope::default()
            },
            ..SquareChannel::default()
        };
        self.ch3 = WaveChannel::default();
        if self.style != AudioStyle::Gba {
            // wavedata8 = 00 FF 00 FF ... as set by the C reset.
            self.ch3.wavedata32 = [0xFF00_FF00; 8];
        }
        self.ch4 = NoiseChannel {
            envelope: Envelope {
                dead: 2,
                ..Envelope::default()
            },
            ..NoiseChannel::default()
        };
        self.frame = 0;
        self.sample_interval = SAMPLE_INTERVAL * GB_MAX_SAMPLES as i32;
        self.last_sample = 0;
        self.sample_index = 0;
        self.cap_left = 0;
        self.cap_right = 0;
        host.clear_audio_buffer();
        self.playing_ch1 = false;
        self.playing_ch2 = false;
        self.playing_ch3 = false;
        self.playing_ch4 = false;
        if host.model() & GB_MODEL_SGB == 0 {
            self.playing_ch1 = true;
            self.enable = true;
            let value = host.read_io(GB_REG_NR52) | 0x01;
            host.write_io(GB_REG_NR52, value);
        }
    }

    /// `GBAudioResizeBuffer`.
    pub fn resize_buffer<H: AudioHost>(&mut self, host: &mut H, samples: usize) {
        host.lock_audio();
        self.samples = samples;
        host.consume_audio();
    }

    /// `_writeSweep`: returns `false` when the sweep unit is switched off.
    fn write_sweep(&mut self, value: u8) -> bool {
        let sweep = &mut self.ch1.sweep;
        sweep.shift = field_u8(value, 0, 3);
        let old_direction = sweep.direction;
        sweep.direction = bit_u8(value, 3);
        let mut on = true;
        if sweep.occurred && old_direction && !sweep.direction {
            on = false;
        }
        sweep.occurred = false;
        sweep.time = field_u8(value, 4, 3);
        if sweep.time == 0 {
            sweep.time = 8;
        }
        on
    }

    /// `GBAudioWriteNR10`.
    pub fn write_nr10<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x1);
        if !self.write_sweep(value) {
            self.playing_ch1 = false;
            nr52_and(host, !0x01);
        }
    }

    /// `GBAudioWriteNR11`.
    pub fn write_nr11<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x1);
        write_duty(&mut self.ch1.envelope, value);
        self.ch1.control.length = 64 - self.ch1.envelope.length;
    }

    /// `GBAudioWriteNR12`.
    pub fn write_nr12<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x1);
        if !write_envelope(&mut self.ch1.envelope, value, self.style) {
            self.playing_ch1 = false;
            nr52_and(host, !0x01);
        }
    }

    /// `GBAudioWriteNR13`.
    pub fn write_nr13<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x1);
        self.ch1.control.frequency &= 0x700;
        self.ch1.control.frequency |= i32::from(value);
    }

    /// `GBAudioWriteNR14`.
    pub fn write_nr14<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x1);
        let control = u16::from(value) << 8;
        self.ch1.control.frequency &= 0xFF;
        self.ch1.control.frequency |= i32::from(control & 0x7FF);
        let was_stop = self.ch1.control.stop;
        self.ch1.control.stop = bit_u16(control, 14);
        if !was_stop && self.ch1.control.stop && self.ch1.control.length != 0 && self.frame & 1 == 0
        {
            self.ch1.control.length -= 1;
            if self.ch1.control.length == 0 {
                self.playing_ch1 = false;
            }
        }
        if bit_u16(control, 15) {
            self.playing_ch1 = reset_envelope(&mut self.ch1.envelope, self.style);
            self.ch1.sweep.real_frequency = self.ch1.control.frequency;
            reset_sweep(&mut self.ch1.sweep);
            if self.playing_ch1 && self.ch1.sweep.shift != 0 {
                self.playing_ch1 = update_sweep(&mut self.ch1, true);
            }
            if self.ch1.control.length == 0 {
                self.ch1.control.length = 64;
                if self.ch1.control.stop && self.frame & 1 == 0 {
                    self.ch1.control.length -= 1;
                }
            }
            update_square_sample(&mut self.ch1);
        }
        nr52_and(host, !0x01);
        nr52_or(host, u8::from(self.playing_ch1));
    }

    /// `GBAudioWriteNR21`.
    pub fn write_nr21<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x2);
        write_duty(&mut self.ch2.envelope, value);
        self.ch2.control.length = 64 - self.ch2.envelope.length;
    }

    /// `GBAudioWriteNR22`.
    pub fn write_nr22<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x2);
        if !write_envelope(&mut self.ch2.envelope, value, self.style) {
            self.playing_ch2 = false;
            nr52_and(host, !0x02);
        }
    }

    /// `GBAudioWriteNR23`.
    pub fn write_nr23<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x2);
        self.ch2.control.frequency &= 0x700;
        self.ch2.control.frequency |= i32::from(value);
    }

    /// `GBAudioWriteNR24`.
    pub fn write_nr24<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x2);
        let control = u16::from(value) << 8;
        self.ch2.control.frequency &= 0xFF;
        self.ch2.control.frequency |= i32::from(control & 0x7FF);
        let was_stop = self.ch2.control.stop;
        self.ch2.control.stop = bit_u16(control, 14);
        if !was_stop && self.ch2.control.stop && self.ch2.control.length != 0 && self.frame & 1 == 0
        {
            self.ch2.control.length -= 1;
            if self.ch2.control.length == 0 {
                self.playing_ch2 = false;
            }
        }
        if bit_u16(control, 15) {
            self.playing_ch2 = reset_envelope(&mut self.ch2.envelope, self.style);
            if self.ch2.control.length == 0 {
                self.ch2.control.length = 64;
                if self.ch2.control.stop && self.frame & 1 == 0 {
                    self.ch2.control.length -= 1;
                }
            }
            update_square_sample(&mut self.ch2);
        }
        nr52_and(host, !0x02);
        nr52_or(host, u8::from(self.playing_ch2) << 1);
    }

    /// `GBAudioWriteNR30`.
    pub fn write_nr30<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x4);
        self.ch3.enable = bit_u8(value, 7);
        if !self.ch3.enable {
            self.playing_ch3 = false;
            nr52_and(host, !0x04);
        }
    }

    /// `GBAudioWriteNR31`.
    pub fn write_nr31<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x4);
        self.ch3.length = 256 - u32::from(value);
    }

    /// `GBAudioWriteNR32`.
    pub fn write_nr32<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x4);
        self.ch3.volume = field_u8(value, 5, 2);
        let mut sample = self.ch3.wave_byte((self.ch3.window >> 1) as usize);
        if self.ch3.window & 1 == 0 {
            sample >>= 4;
        }
        sample &= 0xF;
        let volume = match self.ch3.volume {
            0 => 4,
            1 => 0,
            2 => 1,
            _ => 2,
        };
        self.ch3.sample = (sample >> volume) as i8;
    }

    /// `GBAudioWriteNR33`.
    pub fn write_nr33<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x4);
        self.ch3.rate &= 0x700;
        self.ch3.rate |= i32::from(value);
    }

    /// `GBAudioWriteNR34`.
    pub fn write_nr34<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x4);
        let control = u16::from(value) << 8;
        self.ch3.rate &= 0xFF;
        self.ch3.rate |= i32::from(control & 0x7FF);
        let was_stop = self.ch3.stop;
        self.ch3.stop = bit_u16(control, 14);
        if !was_stop && self.ch3.stop && self.ch3.length != 0 && self.frame & 1 == 0 {
            self.ch3.length -= 1;
            if self.ch3.length == 0 {
                self.playing_ch3 = false;
            }
        }
        let was_enable = self.playing_ch3;
        if bit_u16(control, 15) {
            self.playing_ch3 = self.ch3.enable;
            if self.ch3.length == 0 {
                self.ch3.length = 256;
                if self.ch3.stop && self.frame & 1 == 0 {
                    self.ch3.length -= 1;
                }
            }
            if self.style == AudioStyle::Dmg && was_enable && self.playing_ch3 && self.ch3.readable
            {
                let source = (self.ch3.window >> 1) as usize;
                if self.ch3.window < 8 {
                    let value = self.ch3.wave_byte(source);
                    self.ch3.set_wave_byte(0, value);
                } else {
                    let base = source & !3;
                    let copy = [
                        self.ch3.wave_byte(base),
                        self.ch3.wave_byte(base + 1),
                        self.ch3.wave_byte(base + 2),
                        self.ch3.wave_byte(base + 3),
                    ];
                    for (i, value) in copy.into_iter().enumerate() {
                        self.ch3.set_wave_byte(i, value);
                    }
                }
            }
            self.ch3.window = 0;
            if self.style == AudioStyle::Dmg {
                self.ch3.sample = 0;
            }
        }
        if self.playing_ch3 {
            self.ch3.readable = self.style != AudioStyle::Dmg;
            // The cycle delay matches the C TODO; it is part of observable timing.
            self.ch3.next_update =
                host.current_time() + (6 + 2 * (2048 - self.ch3.rate)) * self.timing_factor;
        }
        nr52_and(host, !0x04);
        nr52_or(host, u8::from(self.playing_ch3) << 2);
    }

    /// `GBAudioWriteNR41`.
    pub fn write_nr41<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x8);
        write_duty(&mut self.ch4.envelope, value);
        self.ch4.length = 64 - self.ch4.envelope.length;
    }

    /// `GBAudioWriteNR42`.
    pub fn write_nr42<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x8);
        if !write_envelope(&mut self.ch4.envelope, value, self.style) {
            self.playing_ch4 = false;
            nr52_and(host, !0x08);
        }
    }

    /// `GBAudioWriteNR43`.
    pub fn write_nr43<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x8);
        self.ch4.ratio = field_u8(value, 0, 3);
        self.ch4.frequency = field_u8(value, 4, 4);
        self.ch4.power = bit_u8(value, 3);
    }

    /// `GBAudioWriteNR44`.
    pub fn write_nr44<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0x8);
        let was_stop = self.ch4.stop;
        self.ch4.stop = bit_u8(value, 6);
        if !was_stop && self.ch4.stop && self.ch4.length != 0 && self.frame & 1 == 0 {
            self.ch4.length -= 1;
            if self.ch4.length == 0 {
                self.playing_ch4 = false;
            }
        }
        if bit_u8(value, 7) {
            self.playing_ch4 = reset_envelope(&mut self.ch4.envelope, self.style);
            self.ch4.lfsr = 0;
            if self.ch4.length == 0 {
                self.ch4.length = 64;
                if self.ch4.stop && self.frame & 1 == 0 {
                    self.ch4.length -= 1;
                }
            }
            if self.playing_ch4 {
                self.ch4.last_event = host.current_time() as u32;
            }
        }
        nr52_and(host, !0x08);
        nr52_or(host, u8::from(self.playing_ch4) << 3);
    }

    /// `GBAudioWriteNR50`.
    pub fn write_nr50<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0xF);
        self.volume_right = value & 7;
        self.volume_left = (value >> 4) & 7;
    }

    /// `GBAudioWriteNR51`.
    pub fn write_nr51<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host, host.current_time(), 0xF);
        self.ch1_right = bit_u8(value, 0);
        self.ch2_right = bit_u8(value, 1);
        self.ch3_right = bit_u8(value, 2);
        self.ch4_right = bit_u8(value, 3);
        self.ch1_left = bit_u8(value, 4);
        self.ch2_left = bit_u8(value, 5);
        self.ch3_left = bit_u8(value, 6);
        self.ch4_left = bit_u8(value, 7);
    }

    /// `GBAudioWriteNR52`.
    pub fn write_nr52<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        let was_enable = self.enable;
        self.enable = bit_u8(value, 7);
        if !self.enable {
            self.playing_ch1 = false;
            self.playing_ch2 = false;
            self.playing_ch3 = false;
            self.playing_ch4 = false;
            self.write_nr10(host, 0);
            self.write_nr12(host, 0);
            self.write_nr13(host, 0);
            self.write_nr14(host, 0);
            self.write_nr22(host, 0);
            self.write_nr23(host, 0);
            self.write_nr24(host, 0);
            self.write_nr30(host, 0);
            self.write_nr32(host, 0);
            self.write_nr33(host, 0);
            self.write_nr34(host, 0);
            self.write_nr42(host, 0);
            self.write_nr43(host, 0);
            self.write_nr44(host, 0);
            self.write_nr50(host, 0);
            self.write_nr51(host, 0);
            if self.style != AudioStyle::Dmg {
                self.write_nr11(host, 0);
                self.write_nr21(host, 0);
                self.write_nr31(host, 0);
                self.write_nr41(host, 0);
            }

            host.write_io(GB_REG_NR10, 0);
            host.write_io(GB_REG_NR11, 0);
            host.write_io(GB_REG_NR12, 0);
            host.write_io(GB_REG_NR13, 0);
            host.write_io(GB_REG_NR14, 0);
            host.write_io(GB_REG_NR21, 0);
            host.write_io(GB_REG_NR22, 0);
            host.write_io(GB_REG_NR23, 0);
            host.write_io(GB_REG_NR24, 0);
            host.write_io(GB_REG_NR30, 0);
            host.write_io(GB_REG_NR31, 0);
            host.write_io(GB_REG_NR32, 0);
            host.write_io(GB_REG_NR33, 0);
            host.write_io(GB_REG_NR34, 0);
            host.write_io(GB_REG_NR42, 0);
            host.write_io(GB_REG_NR43, 0);
            host.write_io(GB_REG_NR44, 0);
            host.write_io(GB_REG_NR50, 0);
            host.write_io(GB_REG_NR51, 0);
            if self.style != AudioStyle::Dmg {
                host.write_io(GB_REG_NR11, 0);
                host.write_io(GB_REG_NR21, 0);
                host.write_io(GB_REG_NR31, 0);
                host.write_io(GB_REG_NR41, 0);
            }
            nr52_and(host, 0xF0);
        } else if !was_enable {
            self.skip_frame = false;
            self.frame = 7;
            if host.timer_internal_div() & (0x100 << host.double_speed()) != 0 {
                self.skip_frame = true;
            }
        }
    }

    /// `GBAudioRun`.
    ///
    /// `channels` selects which units are clocked: bit 0-3 for channels 1-4 and `0x1F` for all
    /// four without the internal resample that a partial run performs.
    pub fn run<H: AudioHost>(&mut self, host: &mut H, timestamp: i32, channels: u32) {
        if !self.enable {
            return;
        }
        if channels != 0x1F
            && timestamp.wrapping_sub(self.last_sample) > SAMPLE_INTERVAL * self.timing_factor
        {
            self.sample(host, timestamp);
        }

        if channels & 0x1 != 0
            && ((self.playing_ch1 && self.ch1.envelope.dead != 2)
                || timestamp.wrapping_sub(self.ch1.last_update) > 0x4000_0000
                || channels == 0x1)
        {
            let period = 4 * (2048 - self.ch1.control.frequency) * self.timing_factor;
            let diff = timestamp.wrapping_sub(self.ch1.last_update);
            if diff >= period {
                let diff = diff / period;
                self.ch1.index = ((i32::from(self.ch1.index) + diff) & 7) as u8;
                self.ch1.last_update = self.ch1.last_update.wrapping_add(diff.wrapping_mul(period));
                update_square_sample(&mut self.ch1);
            }
        }
        if channels & 0x2 != 0
            && ((self.playing_ch2 && self.ch2.envelope.dead != 2)
                || timestamp.wrapping_sub(self.ch2.last_update) > 0x4000_0000
                || channels == 0x2)
        {
            let period = 4 * (2048 - self.ch2.control.frequency) * self.timing_factor;
            let diff = timestamp.wrapping_sub(self.ch2.last_update);
            if diff >= period {
                let diff = diff / period;
                self.ch2.index = ((i32::from(self.ch2.index) + diff) & 7) as u8;
                self.ch2.last_update = self.ch2.last_update.wrapping_add(diff.wrapping_mul(period));
                update_square_sample(&mut self.ch2);
            }
        }
        if self.playing_ch3 && channels & 0x4 != 0 {
            let cycles = 2 * (2048 - self.ch3.rate) * self.timing_factor;
            let mut diff = timestamp.wrapping_sub(self.ch3.next_update);
            if diff >= 0 {
                diff = diff / cycles + 1;
                let volume = match self.ch3.volume {
                    0 => 4,
                    1 => 0,
                    2 => 1,
                    _ => 2,
                };
                if self.style == AudioStyle::Gba {
                    let mut start = 7;
                    let mut end = 0;
                    let mut mask = 0x1F;
                    if self.ch3.size {
                        mask = 0x3F;
                    } else if self.ch3.bank {
                        end = 4;
                    } else {
                        start = 3;
                    }
                    for _ in 0..(diff & mask) {
                        // The C original redeclares bitsCarry inside this loop, so each
                        // iteration starts from the current word at `end`.
                        let mut bits_carry = self.ch3.wavedata32[end] & 0x0000_00F0;
                        let mut bits;
                        let mut i = start;
                        loop {
                            bits = self.ch3.wavedata32[i] & 0x0000_00F0;
                            self.ch3.wavedata32[i] = ((self.ch3.wavedata32[i] & 0x0F0F_0F0F) << 4)
                                | ((self.ch3.wavedata32[i] & 0xF0F0_F000) >> 12);
                            self.ch3.wavedata32[i] |= bits_carry << 20;
                            bits_carry = bits;
                            if i == end {
                                break;
                            }
                            i -= 1;
                        }
                        self.ch3.sample = (bits_carry >> 4) as u8 as i8;
                    }
                } else {
                    self.ch3.window = (self.ch3.window + diff) & 0x1F;
                    let mut sample = self.ch3.wave_byte((self.ch3.window >> 1) as usize);
                    if self.ch3.window & 1 == 0 {
                        sample >>= 4;
                    }
                    sample &= 0xF;
                    self.ch3.sample = sample as i8;
                }
                if self.ch3.volume > 3 {
                    self.ch3.sample = self
                        .ch3
                        .sample
                        .wrapping_add(self.ch3.sample.wrapping_shl(1));
                }
                self.ch3.sample >>= volume;
                self.ch3.next_update = self.ch3.next_update.wrapping_add(diff.wrapping_mul(cycles));
                self.ch3.readable = true;
            }
            if self.style == AudioStyle::Dmg && self.ch3.readable {
                let diff = timestamp
                    .wrapping_sub(self.ch3.next_update)
                    .wrapping_add(cycles);
                if diff >= 4 {
                    self.ch3.readable = false;
                }
            }
        }
        if self.playing_ch4 && channels & 0x8 != 0 {
            const NOISE_MASK_TABLE: [u16; 0x40] = [
                0x3f, 0x3e, 0x3c, 0x3d, 0x39, 0x38, 0x3a, 0x3b, 0x33, 0x32, 0x30, 0x31, 0x35, 0x34,
                0x36, 0x37, 0x27, 0x26, 0x24, 0x25, 0x21, 0x20, 0x22, 0x23, 0x2b, 0x2a, 0x28, 0x29,
                0x2d, 0x2c, 0x2e, 0x2f, 0x0f, 0x0e, 0x0c, 0x0d, 0x09, 0x08, 0x0a, 0x0b, 0x03, 0x02,
                0x00, 0x01, 0x05, 0x04, 0x06, 0x07, 0x17, 0x16, 0x14, 0x15, 0x11, 0x10, 0x12, 0x13,
                0x1b, 0x1a, 0x18, 0x19, 0x1d, 0x1c, 0x1e, 0x1f,
            ];
            const NOISE_POPULATION_TABLE: [u16; 0x40] = [
                6, 5, 4, 5, 4, 3, 4, 5, 4, 3, 2, 3, 4, 3, 4, 5, 4, 3, 2, 3, 2, 1, 2, 3, 4, 3, 2, 3,
                4, 3, 4, 5, 4, 3, 2, 3, 2, 1, 2, 3, 2, 1, 0, 1, 2, 1, 2, 3, 4, 3, 2, 3, 2, 1, 2, 3,
                4, 3, 2, 3, 4, 3, 4, 5,
            ];

            let mut cycles = if self.ch4.ratio != 0 {
                2 * self.ch4.ratio
            } else {
                1
            };
            cycles <<= self.ch4.frequency;
            cycles *= 8 * self.timing_factor;

            let diff = timestamp.wrapping_sub(self.ch4.last_event as i32);
            if diff >= cycles {
                let mut last = 0;
                let mut samples = 0;
                let mut positive_samples = 0;
                let mut lsb = 0;
                let coeff;
                let mut bits = 0;
                if self.ch4.power {
                    coeff = 0x4040;
                } else {
                    // Batch five steps at a time when possible.
                    while last + cycles * 5 <= diff {
                        bits = self.ch4.lfsr & 0x3F;
                        self.ch4.lfsr >>= 5;
                        self.ch4.lfsr |= (0x4000 * u32::from(NOISE_MASK_TABLE[bits as usize])) >> 4;
                        self.ch4.lfsr &= 0x7FFF;
                        samples += 5;
                        positive_samples += i32::from(NOISE_POPULATION_TABLE[bits as usize]);
                        last += cycles * 5;
                    }
                    lsb = i32::from(NOISE_MASK_TABLE[bits as usize] & 1);
                    coeff = 0x4000;
                }
                while last + cycles <= diff {
                    lsb = ((self.ch4.lfsr ^ (self.ch4.lfsr >> 1) ^ 1) & 1) as i32;
                    self.ch4.lfsr >>= 1;
                    if lsb != 0 {
                        self.ch4.lfsr |= coeff;
                    } else {
                        self.ch4.lfsr &= !coeff;
                    }
                    samples += 1;
                    positive_samples += lsb;
                    last += cycles;
                }
                self.ch4.sample = (lsb * self.ch4.envelope.current_volume) as i8;
                self.ch4.n_samples += samples;
                self.ch4.samples += positive_samples * self.ch4.envelope.current_volume;
                self.ch4.last_event = self.ch4.last_event.wrapping_add(last as u32);
            }
        }
    }

    /// `GBAudioUpdateFrame`, called by the timer unit's frame sequencer.
    pub fn update_frame<H: AudioHost>(&mut self, host: &mut H) {
        if !self.enable {
            return;
        }
        if self.skip_frame {
            self.skip_frame = false;
            return;
        }
        self.run(host, host.current_time(), 0x7);

        let frame = (self.frame + 1) & 7;
        self.frame = frame;

        match frame {
            2 | 6 => {
                if self.ch1.sweep.enable {
                    self.ch1.sweep.step -= 1;
                    if self.ch1.sweep.step == 0 {
                        if !update_sweep(&mut self.ch1, false) {
                            self.playing_ch1 = false;
                        }
                        nr52_and(host, !0x01);
                        nr52_or(host, u8::from(self.playing_ch1));
                    }
                }
                self.update_lengths(host);
            }
            0 | 4 => self.update_lengths(host),
            7 => {
                if self.playing_ch1 && self.ch1.envelope.dead == 0 {
                    self.ch1.envelope.next_step -= 1;
                    if self.ch1.envelope.next_step == 0 {
                        update_envelope(&mut self.ch1.envelope);
                        update_square_sample(&mut self.ch1);
                    }
                }
                if self.playing_ch2 && self.ch2.envelope.dead == 0 {
                    self.ch2.envelope.next_step -= 1;
                    if self.ch2.envelope.next_step == 0 {
                        update_envelope(&mut self.ch2.envelope);
                        update_square_sample(&mut self.ch2);
                    }
                }
                if self.playing_ch4 && self.ch4.envelope.dead == 0 {
                    self.ch4.envelope.next_step -= 1;
                    if self.ch4.envelope.next_step == 0 {
                        let sample = self.ch4.sample;
                        update_envelope(&mut self.ch4.envelope);
                        self.ch4.sample =
                            (i32::from(sample > 0) * self.ch4.envelope.current_volume) as i8;
                        if self.ch4.n_samples != 0 {
                            self.ch4.samples -= i32::from(sample);
                            self.ch4.samples += i32::from(self.ch4.sample);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn update_lengths<H: AudioHost>(&mut self, host: &mut H) {
        if self.ch1.control.length != 0 && self.ch1.control.stop {
            self.ch1.control.length -= 1;
            if self.ch1.control.length == 0 {
                self.playing_ch1 = false;
                nr52_and(host, !0x01);
            }
        }
        if self.ch2.control.length != 0 && self.ch2.control.stop {
            self.ch2.control.length -= 1;
            if self.ch2.control.length == 0 {
                self.playing_ch2 = false;
                nr52_and(host, !0x02);
            }
        }
        if self.ch3.length != 0 && self.ch3.stop {
            self.ch3.length -= 1;
            if self.ch3.length == 0 {
                self.playing_ch3 = false;
                nr52_and(host, !0x04);
            }
        }
        if self.ch4.length != 0 && self.ch4.stop {
            self.ch4.length -= 1;
            if self.ch4.length == 0 {
                self.playing_ch4 = false;
                nr52_and(host, !0x08);
            }
        }
    }

    /// `_coalesceNoiseChannel`, which also consumes the accumulated noise samples.
    fn coalesce_noise(&mut self) -> i16 {
        if self.ch4.n_samples <= 1 {
            return i16::from(self.ch4.sample) << 3;
        }
        let sample = (self.ch4.samples << 3) / self.ch4.n_samples;
        self.ch4.n_samples = 0;
        self.ch4.samples = 0;
        sample as i16
    }

    /// `GBAudioSamplePSG`.
    #[must_use]
    pub fn sample_psg(&mut self) -> (i16, i16) {
        let dc_offset = if self.style == AudioStyle::Gba {
            0
        } else {
            -0x8
        };
        let mut left = dc_offset;
        let mut right = dc_offset;

        if !self.force_disable_ch[0] {
            if self.ch1_left {
                left += i32::from(self.ch1.sample);
            }
            if self.ch1_right {
                right += i32::from(self.ch1.sample);
            }
        }
        if !self.force_disable_ch[1] {
            if self.ch2_left {
                left += i32::from(self.ch2.sample);
            }
            if self.ch2_right {
                right += i32::from(self.ch2.sample);
            }
        }
        if !self.force_disable_ch[2] {
            if self.ch3_left {
                left += i32::from(self.ch3.sample);
            }
            if self.ch3_right {
                right += i32::from(self.ch3.sample);
            }
        }

        left <<= 3;
        right <<= 3;

        if !self.force_disable_ch[3] {
            let sample = if self.style == AudioStyle::Gba {
                i32::from(self.ch4.sample) << 3
            } else {
                i32::from(self.coalesce_noise())
            };
            if self.ch4_left {
                left += sample;
            }
            if self.ch4_right {
                right += sample;
            }
        }

        (
            (left * (1 + i32::from(self.volume_left))) as i16,
            (right * (1 + i32::from(self.volume_right))) as i16,
        )
    }

    /// `GBAudioSample`: fill up to `GB_MAX_SAMPLES` filtered output frames.
    pub fn sample<H: AudioHost>(&mut self, host: &mut H, timestamp: i32) {
        let interval = SAMPLE_INTERVAL * self.timing_factor;
        let mut timestamp = timestamp
            .wrapping_sub(self.last_sample)
            .wrapping_sub(self.sample_index.wrapping_mul(interval));

        let mut sample = self.sample_index;
        while timestamp >= interval && sample < GB_MAX_SAMPLES as i32 {
            self.run(
                host,
                sample.wrapping_mul(interval).wrapping_add(self.last_sample),
                0x1F,
            );
            let (left, right) = self.sample_psg();
            let sample_left = ((i32::from(left) * self.master_volume * 6) >> 7) as i16;
            let sample_right = ((i32::from(right) * self.master_volume * 6) >> 7) as i16;

            let degraded_left = sample_left.wrapping_sub((self.cap_left >> 16) as i16);
            let degraded_right = sample_right.wrapping_sub((self.cap_right >> 16) as i16);
            self.cap_left = (i32::from(sample_left) << 16)
                .wrapping_sub(i32::from(degraded_left).wrapping_mul(FILTER));
            self.cap_right = (i32::from(sample_right) << 16)
                .wrapping_sub(i32::from(degraded_right).wrapping_mul(FILTER));

            self.current_samples[sample as usize] =
                StereoSample::new(degraded_left, degraded_right);
            sample += 1;
            timestamp = timestamp.wrapping_sub(interval);
        }

        self.sample_index = sample;
        if sample == GB_MAX_SAMPLES as i32 {
            self.last_sample = self
                .last_sample
                .wrapping_add(interval * GB_MAX_SAMPLES as i32);
            self.sample_index = 0;
        }
    }

    /// `_sample`: the sample event callback, including the ring-buffer/stream/sync hooks.
    pub fn on_sample_event<H: AudioHost>(&mut self, host: &mut H, cycles_late: u32) {
        self.sample(host, host.current_time());

        host.lock_audio();
        host.push_audio(&self.current_samples);
        if host.has_stream() {
            if host.posts_audio_frame() {
                for frame in &self.current_samples {
                    host.post_audio_frame(frame.left, frame.right);
                }
            }
            if host.posts_audio_buffer() {
                let produced = host.audio_buffer_available();
                if produced >= self.samples {
                    host.post_audio_buffer(produced);
                }
            }
        }
        if !host.produce_audio() {
            host.interrupt();
        }
        let delay = self
            .sample_interval
            .wrapping_mul(self.timing_factor)
            .wrapping_sub(cycles_late as i32);
        host.schedule_sample(delay);
    }

    /// Audio-register write, mirroring the audio half of `GBIOWrite`.
    ///
    /// Applies the enable gating (and the DMG-only writes while disabled), performs the
    /// channel update, then stores the final value into `memory.io[address]`.
    pub fn write_register<H: AudioHost>(&mut self, host: &mut H, address: u8, value: u8) {
        let mut value = value;
        match address {
            GB_REG_NR10 => {
                if self.enable {
                    self.write_nr10(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR11 => {
                if self.enable {
                    self.write_nr11(host, value);
                } else {
                    if self.style == AudioStyle::Dmg {
                        self.write_nr11(host, value & register_mask(GB_REG_NR11));
                    }
                    value = 0;
                }
            }
            GB_REG_NR12 => {
                if self.enable {
                    self.write_nr12(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR13 => {
                if self.enable {
                    self.write_nr13(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR14 => {
                if self.enable {
                    self.write_nr14(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR21 => {
                if self.enable {
                    self.write_nr21(host, value);
                } else {
                    if self.style == AudioStyle::Dmg {
                        self.write_nr21(host, value & register_mask(GB_REG_NR21));
                    }
                    value = 0;
                }
            }
            GB_REG_NR22 => {
                if self.enable {
                    self.write_nr22(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR23 => {
                if self.enable {
                    self.write_nr23(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR24 => {
                if self.enable {
                    self.write_nr24(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR30 => {
                if self.enable {
                    self.write_nr30(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR31 => {
                if self.enable || self.style == AudioStyle::Dmg {
                    self.write_nr31(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR32 => {
                if self.enable {
                    self.write_nr32(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR33 => {
                if self.enable {
                    self.write_nr33(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR34 => {
                if self.enable {
                    self.write_nr34(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR41 => {
                if self.enable || self.style == AudioStyle::Dmg {
                    self.write_nr41(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR42 => {
                if self.enable {
                    self.write_nr42(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR43 => {
                if self.enable {
                    self.write_nr43(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR44 => {
                if self.enable {
                    self.write_nr44(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR50 => {
                if self.enable {
                    self.write_nr50(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR51 => {
                if self.enable {
                    self.write_nr51(host, value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR52 => {
                self.write_nr52(host, value);
                value &= 0x80;
                value |= host.read_io(GB_REG_NR52) & 0x0F;
            }
            GB_REG_WAVE_0..=GB_REG_WAVE_F => {
                self.run(host, host.current_time(), 0x4);
                let index = usize::from(address - GB_REG_WAVE_0);
                if !self.playing_ch3 {
                    self.ch3.set_wave_byte(index, value);
                } else if self.ch3.readable || self.style == AudioStyle::Cgb {
                    self.ch3
                        .set_wave_byte((self.ch3.window >> 1) as usize, value);
                }
            }
            _ => return,
        }
        host.write_io(address, value);
    }

    /// Audio-register read, mirroring the audio half of `GBIORead`.
    ///
    /// Wave RAM returns its byte (or `0xFF` while unavailable on DMG), the PCM registers return
    /// the channel nibbles on CGB, and the NR registers are ORed with `_registerMask`.
    pub fn read_register<H: AudioHost>(&mut self, host: &mut H, address: u8) -> u8 {
        match address {
            GB_REG_WAVE_0..=GB_REG_WAVE_F => {
                if self.playing_ch3 {
                    self.run(host, host.current_time(), 0x4);
                    if self.ch3.readable || self.style == AudioStyle::Cgb {
                        return self.ch3.wave_byte((self.ch3.window >> 1) as usize);
                    }
                    return 0xFF;
                }
                return self.ch3.wave_byte(usize::from(address - GB_REG_WAVE_0));
            }
            GB_REG_PCM12 if host.model() >= GB_MODEL_CGB && self.enable => {
                self.run(host, host.current_time(), 0x3);
                return (i32::from(self.ch1.sample) | (i32::from(self.ch2.sample) << 4)) as u8;
            }
            GB_REG_PCM34 if host.model() >= GB_MODEL_CGB && self.enable => {
                self.run(host, host.current_time(), 0xC);
                return (i32::from(self.ch3.sample) | (i32::from(self.ch4.sample) << 4)) as u8;
            }
            _ => {}
        }
        host.read_io(address) | register_mask(address)
    }
}

fn update_square_sample(ch: &mut SquareChannel) {
    const DUTY: [[i8; 8]; 4] = [
        [0, 0, 0, 0, 0, 0, 0, 1],
        [1, 0, 0, 0, 0, 0, 0, 1],
        [1, 0, 0, 0, 0, 1, 1, 1],
        [0, 1, 1, 1, 1, 1, 1, 0],
    ];
    ch.sample =
        DUTY[ch.envelope.duty as usize][usize::from(ch.index)] * (ch.envelope.current_volume as i8);
}

/// `_resetEnvelope`.
fn reset_envelope(envelope: &mut Envelope, style: AudioStyle) -> bool {
    envelope.current_volume = envelope.initial_volume;
    envelope.next_step = envelope.step_time;
    update_envelope_dead(envelope, style);
    envelope.initial_volume != 0 || envelope.direction
}

/// `_updateEnvelope`.
fn update_envelope(envelope: &mut Envelope) {
    if envelope.direction {
        envelope.current_volume += 1;
    } else {
        envelope.current_volume -= 1;
    }
    if envelope.current_volume >= 15 {
        envelope.current_volume = 15;
        envelope.dead = 1;
    } else if envelope.current_volume <= 0 {
        envelope.current_volume = 0;
        envelope.dead = 2;
    } else {
        envelope.next_step = envelope.step_time;
    }
}

/// `_updateEnvelopeDead`.
fn update_envelope_dead(envelope: &mut Envelope, style: AudioStyle) {
    if envelope.step_time == 0 {
        envelope.dead = if envelope.current_volume != 0 { 1 } else { 2 };
    } else if !envelope.direction && envelope.current_volume == 0 {
        envelope.dead = 2;
    } else if envelope.direction && envelope.current_volume == 0xF {
        envelope.dead = 1;
    } else if envelope.dead != 0 {
        // Only GBA reloads the step; DMG/CGB/AGB just clear the dead flag (C TODO).
        if style == AudioStyle::Gba {
            envelope.next_step = envelope.step_time;
        }
        envelope.dead = 0;
    }
}

/// `_resetSweep`.
fn reset_sweep(sweep: &mut Sweep) {
    sweep.step = sweep.time;
    sweep.enable = sweep.step != 8 || sweep.shift != 0;
    sweep.occurred = false;
}

/// `_writeDuty`.
fn write_duty(envelope: &mut Envelope, value: u8) {
    envelope.length = field_u8(value, 0, 6);
    envelope.duty = field_u8(value, 6, 2);
}

/// `_writeEnvelope`.
fn write_envelope(envelope: &mut Envelope, value: u8, style: AudioStyle) -> bool {
    let old_direction = envelope.direction;
    envelope.step_time = field_u8(value, 0, 3);
    envelope.direction = bit_u8(value, 3);
    envelope.initial_volume = field_u8(value, 4, 4);
    if envelope.step_time == 0 {
        // TODO: Improve "zombie" mode
        if style == AudioStyle::Dmg {
            envelope.current_volume += 1;
        } else if style == AudioStyle::Cgb {
            if envelope.direction == old_direction {
                if envelope.direction {
                    envelope.current_volume += 1;
                } else {
                    envelope.current_volume += 2;
                }
            } else {
                envelope.current_volume = 0;
            }
        }
        envelope.current_volume &= 0xF;
    }
    update_envelope_dead(envelope, style);
    envelope.initial_volume != 0 || envelope.direction
}

/// `_updateSweep`.
fn update_sweep(ch: &mut SquareChannel, initial: bool) -> bool {
    if initial || ch.sweep.time != 8 {
        let mut frequency = ch.sweep.real_frequency;
        if ch.sweep.direction {
            frequency -= frequency >> ch.sweep.shift;
            if !initial && frequency >= 0 {
                ch.control.frequency = frequency;
                ch.sweep.real_frequency = frequency;
            }
        } else {
            frequency += frequency >> ch.sweep.shift;
            if frequency < 2048 {
                if !initial && ch.sweep.shift != 0 {
                    ch.control.frequency = frequency;
                    ch.sweep.real_frequency = frequency;
                    if !update_sweep(ch, true) {
                        return false;
                    }
                }
            } else {
                return false;
            }
        }
        ch.sweep.occurred = true;
    }
    ch.sweep.step = ch.sweep.time;
    true
}

/// `AUDIO_BUFFER_SAMPLES`, exposed for hosts that mirror the C ring buffer capacity.
#[must_use]
pub const fn audio_buffer_capacity() -> usize {
    AUDIO_BUFFER_SAMPLES
}
