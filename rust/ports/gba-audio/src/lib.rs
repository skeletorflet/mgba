//! Rust port of mGBA's GBA audio unit.
//!
//! This covers `src/gba/audio.c` (the GBA sound wrapper: SOUNDCNT/SOUNDBIAS, wave RAM, the two
//! PCM FIFOs and their DMA requests, output sample generation and the sample/frame events) and
//! the PSG core in `src/gb/audio.c` that the GBA reuses with `GB_AUDIO_GBA` semantics (channels
//! 1-4, envelopes, sweep, length counters, wave RAM rotation, noise LFSR, mixing).
//!
//! The emulator core is replaced by [`AudioHost`]: IO halfword storage, the timing scheduler,
//! the two DMA descriptors used for FIFO refills, and the audio/stream sink. Everything that
//! belongs to the audio hardware itself lives in [`Audio`], and every arithmetic operation is
//! written to match the C original bit for bit.

#![forbid(unsafe_code)]

/// `GBA_ARM7TDMI_FREQUENCY` from `gba.h`.
pub const GBA_ARM7TDMI_FREQUENCY: i32 = 0x100_0000;
/// `GBA_AUDIO_SAMPLES`.
pub const GBA_AUDIO_SAMPLES: usize = 2048;
/// `GBA_AUDIO_VOLUME_MAX`.
pub const GBA_AUDIO_VOLUME_MAX: i32 = 0x100;
/// `GBA_AUDIO_FIFO_SIZE`.
pub const GBA_AUDIO_FIFO_SIZE: usize = 8;
/// `GBA_MAX_SAMPLES`.
pub const GBA_MAX_SAMPLES: usize = 16;
/// `GB_MAX_SAMPLES`.
pub const GB_MAX_SAMPLES: usize = 32;
/// Static `SAMPLE_INTERVAL` in `gba/audio.c`.
pub const SAMPLE_INTERVAL: i32 = GBA_ARM7TDMI_FREQUENCY / 0x4000;
/// Static `SAMPLE_INTERVAL` in `gb/audio.c` (`32`).
const PSG_SAMPLE_INTERVAL: i32 = 32;
/// `FRAME_CYCLES` in `gb/audio.c` (`DMG_SM83_FREQUENCY >> 9`).
const FRAME_CYCLES: i32 = 0x40_0000 >> 9;
/// The GBA PSG runs at four times the GB timing factor.
const PSG_TIMING_FACTOR: i32 = 4;
/// Default `sampleInterval` (`GBA_ARM7TDMI_FREQUENCY / 0x8000`).
const DEFAULT_SAMPLE_INTERVAL: i32 = GBA_ARM7TDMI_FREQUENCY / 0x8000;

/// Halfword index of `SOUNDCNT_X` in `memory.io`.
pub const REG_SOUNDCNT_X_INDEX: usize = 0x84 >> 1;
/// Halfword index of `SOUNDCNT_HI` in `memory.io`.
pub const REG_SOUNDCNT_HI_INDEX: usize = 0x82 >> 1;

pub const GBA_BASE_IO: u32 = 0x0400_0000;
pub const GBA_REG_FIFO_A_LO: u32 = 0x0A0;
pub const GBA_REG_FIFO_B_LO: u32 = 0x0A4;
pub const GBA_DMA_TIMING_CUSTOM: u16 = 3;
pub const GBA_DMA_FIXED: u16 = 2;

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

/// The audio timing events. Priorities match `GBAAudioInit` / `GBAudioInit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioEvent {
    Frame,
    Sample,
}

impl AudioEvent {
    #[must_use]
    pub const fn priority(self) -> u32 {
        match self {
            Self::Frame => 0x10,
            Self::Sample => 0x18,
        }
    }
}

/// A view of one `struct GBADMA` used by the FIFO refill path.
///
/// Only the fields `audio.c` touches are exposed. The DMA controller owns the rest; this is
/// the documented emulator-core seam for `GBAAudioScheduleFifoDma`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DmaFifo {
    pub reg: u16,
    pub dest: u32,
    pub source_offset: i32,
    pub dest_offset: i32,
    pub when: u32,
    pub next_count: i32,
}

impl DmaFifo {
    #[must_use]
    pub const fn timing(self) -> u16 {
        (self.reg >> 12) & 3
    }
}

/// Emulator services used by the audio hardware.
///
/// Implementors are expected to follow mGBA's `mTiming` semantics: `schedule` inserts a
/// re-scheduled event, `until` reports the signed delay until an event, and the caller ticks
/// [`Audio::on_frame_event`] / [`Audio::on_sample_event`] from its scheduler without holding
/// any borrow of the audio state.
pub trait AudioHost {
    /// `mTimingCurrentTime`.
    fn current_time(&self) -> i32;
    /// `mTimingSchedule`.
    fn schedule(&mut self, event: AudioEvent, cycles: i32);
    /// `mTimingDeschedule`.
    fn deschedule(&mut self, event: AudioEvent);
    /// `mTimingUntil`.
    fn until(&self, event: AudioEvent) -> i32;

    /// Read `memory.io[index]` (little-endian halfwords, like mGBA on all supported hosts).
    fn read_io16(&self, index: usize) -> u16;
    /// Write `memory.io[index]`.
    fn write_io16(&mut self, index: usize, value: u16);

    /// Snapshot the DMA descriptor used by a FIFO channel.
    fn dma_fifo(&self, channel: i32) -> Option<DmaFifo>;
    /// Write back a descriptor modified by the FIFO refill path.
    fn set_dma_fifo(&mut self, channel: i32, dma: DmaFifo);
    /// `GBADMARecalculateCycles`.
    fn recalculate_dma_cycles(&mut self);
    /// `GBADMAUpdate`.
    fn dma_update(&mut self);

    /// Append produced frames to the core audio buffer (`mAudioBufferWrite`).
    fn push_audio(&mut self, samples: &[StereoSample]);
    /// Clear the core audio buffer (`mAudioBufferClear`, from `GBAudioReset`).
    fn clear_audio_buffer(&mut self);
    /// Frames currently queued in the core audio buffer (`mAudioBufferAvailable`).
    fn audio_buffer_available(&self) -> usize;
    /// `mAVStream::postAudioFrame`, called once per produced frame.
    fn post_audio_frame(&mut self, left: i16, right: i16);
    /// `mAVStream::postAudioBuffer`, called when enough frames are queued.
    fn post_audio_buffer(&mut self, available: usize);
    /// `mAVStream::audioRateChanged`.
    fn audio_rate_changed(&mut self, rate: u32);
    /// `mCoreSyncProduceAudio`; `false` means the audio thread was interrupted.
    fn produce_audio(&mut self) -> bool;
    /// `GBAInterrupt`.
    fn interrupt(&mut self);
}

/// Bitfield helper: extract `size` bits starting at `start` from a `u16`.
#[must_use]
pub const fn field_u16(value: u16, start: u32, size: u32) -> u16 {
    (value >> start) & ((1u16 << size) - 1)
}

/// Bitfield helper: insert `bits` at `start`.
#[must_use]
pub const fn set_field_u16(value: u16, start: u32, size: u32, bits: u16) -> u16 {
    (value & !(((1u16 << size) - 1) << start)) | ((bits & ((1u16 << size) - 1)) << start)
}

/// Bitfield helper for `u8` registers.
#[must_use]
pub const fn field_u8(value: u8, start: u32, size: u32) -> i32 {
    ((value >> start) & ((1u8 << size) - 1)) as i32
}

/// Extract one bit from a `u16`.
#[must_use]
pub const fn bit_u16(value: u16, bit: u32) -> bool {
    (value >> bit) & 1 != 0
}

/// Extract one bit from a `u8`.
#[must_use]
pub const fn bit_u8(value: u8, bit: u32) -> bool {
    (value >> bit) & 1 != 0
}

#[inline]
fn nr52_read<H: AudioHost>(host: &H) -> u8 {
    (host.read_io16(REG_SOUNDCNT_X_INDEX) & 0xFF) as u8
}

#[inline]
fn nr52_write<H: AudioHost>(host: &mut H, value: u8) {
    let high = host.read_io16(REG_SOUNDCNT_X_INDEX) & 0xFF00;
    host.write_io16(REG_SOUNDCNT_X_INDEX, high | u16::from(value));
}

#[inline]
fn nr52_and<H: AudioHost>(host: &mut H, mask: u8) {
    let value = nr52_read(host) & mask;
    nr52_write(host, value);
}

#[inline]
fn nr52_or<H: AudioHost>(host: &mut H, bits: u8) {
    let value = nr52_read(host) | bits;
    nr52_write(host, value);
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
    /// Little-endian view of the `wavedata8` union member.
    #[must_use]
    pub fn wave_byte(&self, index: usize) -> i8 {
        let word = self.wavedata32[index >> 2];
        (word >> ((index & 3) * 8)) as u8 as i8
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

/// The PSG state (`struct GBAudio`) with the GBA style fixed.
///
/// The `p`, `timing`, `nr52` and audio-buffer members of the C struct are provided by the
/// host in this port. `sampleEvent` belongs to the GBA wrapper and is not part of the PSG
/// for a GBA-only build, so it is omitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Psg {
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
}

impl Psg {
    /// `GBAudioInit` (GBA style; event and buffer wiring happens in the wrapper).
    #[must_use]
    pub fn new(samples: usize) -> Self {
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
            master_volume: 0x100,
        }
    }

    /// `GBAudioReset`.
    ///
    /// Note that like the C original this leaves `enable`, `skipFrame`, the NR50/NR51 mixing
    /// fields and the per-channel force-disable flags untouched.
    pub fn reset(&mut self) {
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
        self.ch4 = NoiseChannel {
            envelope: Envelope {
                dead: 2,
                ..Envelope::default()
            },
            ..NoiseChannel::default()
        };
        self.frame = 0;
        self.sample_interval = PSG_SAMPLE_INTERVAL * GB_MAX_SAMPLES as i32;
        self.last_sample = 0;
        self.sample_index = 0;
        self.cap_left = 0;
        self.cap_right = 0;
        self.playing_ch1 = false;
        self.playing_ch2 = false;
        self.playing_ch3 = false;
        self.playing_ch4 = false;
    }

    /// `GBAudioWriteNR10`.
    pub fn write_nr10<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x1);
        if !write_sweep(&mut self.ch1.sweep, value) {
            self.playing_ch1 = false;
            nr52_and(host, !0x01);
        }
    }

    /// `GBAudioWriteNR11`.
    pub fn write_nr11<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x1);
        write_duty(&mut self.ch1.envelope, value);
        self.ch1.control.length = 64 - self.ch1.envelope.length;
    }

    /// `GBAudioWriteNR12`.
    pub fn write_nr12<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x1);
        if !write_envelope(&mut self.ch1.envelope, value) {
            self.playing_ch1 = false;
            nr52_and(host, !0x01);
        }
    }

    /// `GBAudioWriteNR13`.
    pub fn write_nr13<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x1);
        self.ch1.control.frequency &= 0x700;
        self.ch1.control.frequency |= i32::from(value);
    }

    /// `GBAudioWriteNR14`.
    pub fn write_nr14<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x1);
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
            self.playing_ch1 = reset_envelope(&mut self.ch1.envelope);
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
        self.run(host.current_time(), 0x2);
        write_duty(&mut self.ch2.envelope, value);
        self.ch2.control.length = 64 - self.ch2.envelope.length;
    }

    /// `GBAudioWriteNR22`.
    pub fn write_nr22<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x2);
        if !write_envelope(&mut self.ch2.envelope, value) {
            self.playing_ch2 = false;
            nr52_and(host, !0x02);
        }
    }

    /// `GBAudioWriteNR23`.
    pub fn write_nr23<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x2);
        self.ch2.control.frequency &= 0x700;
        self.ch2.control.frequency |= i32::from(value);
    }

    /// `GBAudioWriteNR24`.
    pub fn write_nr24<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x2);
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
            self.playing_ch2 = reset_envelope(&mut self.ch2.envelope);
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
        self.run(host.current_time(), 0x4);
        self.ch3.enable = bit_u8(value, 7);
        if !self.ch3.enable {
            self.playing_ch3 = false;
            nr52_and(host, !0x04);
        }
    }

    /// `GBAudioWriteNR31`.
    pub fn write_nr31<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x4);
        self.ch3.length = 256 - u32::from(value);
    }

    /// `GBAudioWriteNR32`.
    pub fn write_nr32<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x4);
        self.ch3.volume = field_u8(value, 5, 2);
        self.ch3.sample = self.ch3.wave_byte((self.ch3.window >> 1) as usize);
        if self.ch3.window & 1 == 0 {
            self.ch3.sample >>= 4;
        }
        self.ch3.sample &= 0xF;
        let volume = match self.ch3.volume {
            0 => 4,
            1 => 0,
            2 => 1,
            _ => 2,
        };
        self.ch3.sample >>= volume;
    }

    /// `GBAudioWriteNR33`.
    pub fn write_nr33<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x4);
        self.ch3.rate &= 0x700;
        self.ch3.rate |= i32::from(value);
    }

    /// `GBAudioWriteNR34`.
    pub fn write_nr34<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x4);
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
        if bit_u16(control, 15) {
            self.playing_ch3 = self.ch3.enable;
            if self.ch3.length == 0 {
                self.ch3.length = 256;
                if self.ch3.stop && self.frame & 1 == 0 {
                    self.ch3.length -= 1;
                }
            }
            self.ch3.window = 0;
        }
        if self.playing_ch3 {
            self.ch3.readable = true;
            // The cycle delay matches the C TODO; it is part of observable timing.
            self.ch3.next_update =
                host.current_time() + (6 + 2 * (2048 - self.ch3.rate)) * PSG_TIMING_FACTOR;
        }
        nr52_and(host, !0x04);
        nr52_or(host, u8::from(self.playing_ch3) << 2);
    }

    /// `GBAudioWriteNR41`.
    pub fn write_nr41<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x8);
        write_duty(&mut self.ch4.envelope, value);
        self.ch4.length = 64 - self.ch4.envelope.length;
    }

    /// `GBAudioWriteNR42`.
    pub fn write_nr42<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x8);
        if !write_envelope(&mut self.ch4.envelope, value) {
            self.playing_ch4 = false;
            nr52_and(host, !0x08);
        }
    }

    /// `GBAudioWriteNR43`.
    pub fn write_nr43<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x8);
        self.ch4.ratio = field_u8(value, 0, 3);
        self.ch4.frequency = field_u8(value, 4, 4);
        self.ch4.power = bit_u8(value, 3);
    }

    /// `GBAudioWriteNR44`.
    pub fn write_nr44<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0x8);
        let was_stop = self.ch4.stop;
        self.ch4.stop = bit_u8(value, 6);
        if !was_stop && self.ch4.stop && self.ch4.length != 0 && self.frame & 1 == 0 {
            self.ch4.length -= 1;
            if self.ch4.length == 0 {
                self.playing_ch4 = false;
            }
        }
        if bit_u8(value, 7) {
            self.playing_ch4 = reset_envelope(&mut self.ch4.envelope);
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
        self.run(host.current_time(), 0xF);
        self.volume_right = value & 7;
        self.volume_left = (value >> 4) & 7;
    }

    /// `GBAudioWriteNR51`.
    pub fn write_nr51<H: AudioHost>(&mut self, host: &mut H, value: u8) {
        self.run(host.current_time(), 0xF);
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
            // GBA style is not DMG, so the length/duty registers are cleared too.
            self.write_nr11(host, 0);
            self.write_nr21(host, 0);
            self.write_nr31(host, 0);
            self.write_nr41(host, 0);
            nr52_and(host, 0xF0);
        } else if !was_enable {
            self.skip_frame = false;
            self.frame = 7;
        }
    }

    /// `GBAudioRun` for a GBA-style PSG (`p == NULL`, so no PSG-internal sampling).
    pub fn run(&mut self, timestamp: i32, channels: u32) {
        if !self.enable {
            return;
        }

        if channels & 0x1 != 0
            && ((self.playing_ch1 && self.ch1.envelope.dead != 2)
                || timestamp.wrapping_sub(self.ch1.last_update) > 0x4000_0000
                || channels == 0x1)
        {
            let period = 4 * (2048 - self.ch1.control.frequency) * PSG_TIMING_FACTOR;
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
            let period = 4 * (2048 - self.ch2.control.frequency) * PSG_TIMING_FACTOR;
            let diff = timestamp.wrapping_sub(self.ch2.last_update);
            if diff >= period {
                let diff = diff / period;
                self.ch2.index = ((i32::from(self.ch2.index) + diff) & 7) as u8;
                self.ch2.last_update = self.ch2.last_update.wrapping_add(diff.wrapping_mul(period));
                update_square_sample(&mut self.ch2);
            }
        }
        if self.playing_ch3 && channels & 0x4 != 0 {
            let cycles = 2 * (2048 - self.ch3.rate) * PSG_TIMING_FACTOR;
            let mut diff = timestamp.wrapping_sub(self.ch3.next_update);
            if diff >= 0 {
                diff = diff / cycles + 1;
                let volume = match self.ch3.volume {
                    0 => 4,
                    1 => 0,
                    2 => 1,
                    _ => 2,
                };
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
                let mut bits_carry = self.ch3.wavedata32[end] & 0x0000_00F0;
                for _ in 0..(diff & mask) {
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
            cycles *= 8 * PSG_TIMING_FACTOR;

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

    /// `GBAudioUpdateFrame`.
    pub fn update_frame<H: AudioHost>(&mut self, host: &mut H) {
        if !self.enable {
            return;
        }
        if self.skip_frame {
            self.skip_frame = false;
            return;
        }
        self.run(host.current_time(), 0x7);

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

    /// `GBAudioSamplePSG` for the GBA style (`dcOffset == 0`).
    #[must_use]
    pub fn sample_psg(&self) -> (i16, i16) {
        let mut left = 0;
        let mut right = 0;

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
            let sample = i32::from(self.ch4.sample) << 3;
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

fn reset_envelope(envelope: &mut Envelope) -> bool {
    envelope.current_volume = envelope.initial_volume;
    envelope.next_step = envelope.step_time;
    update_envelope_dead(envelope);
    envelope.initial_volume != 0 || envelope.direction
}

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

fn update_envelope_dead(envelope: &mut Envelope) {
    if envelope.step_time == 0 {
        envelope.dead = if envelope.current_volume != 0 { 1 } else { 2 };
    } else if !envelope.direction && envelope.current_volume == 0 {
        envelope.dead = 2;
    } else if envelope.direction && envelope.current_volume == 0xF {
        envelope.dead = 1;
    } else if envelope.dead != 0 {
        // GBA style reloads the step here (the DMG/CGB TODO in the C original).
        envelope.next_step = envelope.step_time;
        envelope.dead = 0;
    }
}

fn reset_sweep(sweep: &mut Sweep) {
    sweep.step = sweep.time;
    sweep.enable = sweep.step != 8 || sweep.shift != 0;
    sweep.occurred = false;
}

fn write_sweep(sweep: &mut Sweep, value: u8) -> bool {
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

fn write_duty(envelope: &mut Envelope, value: u8) {
    envelope.length = field_u8(value, 0, 6);
    envelope.duty = field_u8(value, 6, 2);
}

fn write_envelope(envelope: &mut Envelope, value: u8) -> bool {
    envelope.step_time = field_u8(value, 0, 3);
    envelope.direction = bit_u8(value, 3);
    envelope.initial_volume = field_u8(value, 4, 4);
    if envelope.step_time == 0 {
        // Only the DMG/CGB zombie modes alter the volume here; GBA does not.
        envelope.current_volume &= 0xF;
    }
    update_envelope_dead(envelope);
    envelope.initial_volume != 0 || envelope.direction
}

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

/// One GBA PCM FIFO (`struct GBAAudioFIFO`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FifoChannel {
    pub fifo: [u32; GBA_AUDIO_FIFO_SIZE],
    pub fifo_write: i32,
    pub fifo_read: i32,
    pub internal_sample: u32,
    pub internal_remaining: i32,
    pub dma_source: i32,
    pub samples: [i8; GBA_MAX_SAMPLES],
}

impl Default for FifoChannel {
    fn default() -> Self {
        Self {
            fifo: [0; GBA_AUDIO_FIFO_SIZE],
            fifo_write: 0,
            fifo_read: 0,
            internal_sample: 0,
            internal_remaining: 0,
            dma_source: 0,
            samples: [0; GBA_MAX_SAMPLES],
        }
    }
}

/// The GBA sound hardware (`struct GBAAudio`) on top of the PSG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audio {
    pub psg: Psg,
    pub ch_a: FifoChannel,
    pub ch_b: FifoChannel,

    pub volume: u8,
    pub volume_ch_a: bool,
    pub volume_ch_b: bool,
    pub ch_a_right: bool,
    pub ch_a_left: bool,
    pub ch_a_timer: bool,
    pub ch_b_right: bool,
    pub ch_b_left: bool,
    pub ch_b_timer: bool,
    pub enable: bool,

    pub samples: usize,
    pub soundbias: u16,

    pub sample_interval: i32,
    pub last_sample: i32,
    pub sample_index: u32,
    pub current_samples: [StereoSample; GBA_MAX_SAMPLES],

    pub force_disable_ch_a: bool,
    pub force_disable_ch_b: bool,
    pub master_volume: i32,
}

impl Audio {
    /// `GBAAudioInit`. Like the C original this does not reset the channel state; call
    /// [`Audio::reset`] afterwards.
    #[must_use]
    pub fn new(samples: usize) -> Self {
        Self {
            psg: Psg::new(samples),
            ch_a: FifoChannel::default(),
            ch_b: FifoChannel::default(),
            volume: 0,
            volume_ch_a: false,
            volume_ch_b: false,
            ch_a_right: false,
            ch_a_left: false,
            ch_a_timer: false,
            ch_b_right: false,
            ch_b_left: false,
            ch_b_timer: false,
            enable: false,
            samples,
            soundbias: 0,
            sample_interval: DEFAULT_SAMPLE_INTERVAL,
            last_sample: 0,
            sample_index: 0,
            current_samples: [StereoSample::default(); GBA_MAX_SAMPLES],
            force_disable_ch_a: false,
            force_disable_ch_b: false,
            master_volume: GBA_AUDIO_VOLUME_MAX,
        }
    }

    /// `GBAAudioReset`.
    pub fn reset<H: AudioHost>(&mut self, host: &mut H) {
        self.psg.reset();
        host.clear_audio_buffer();
        host.deschedule(AudioEvent::Frame);
        host.schedule(AudioEvent::Frame, 0);
        host.deschedule(AudioEvent::Sample);
        host.schedule(AudioEvent::Sample, 0);

        self.ch_a = FifoChannel {
            dma_source: 1,
            ..FifoChannel::default()
        };
        self.ch_b = FifoChannel {
            dma_source: 2,
            ..FifoChannel::default()
        };

        self.soundbias = 0x200;
        self.volume = 0;
        self.volume_ch_a = false;
        self.volume_ch_b = false;
        self.last_sample = 0;
        self.sample_index = 0;
        self.ch_a_right = false;
        self.ch_a_left = false;
        self.ch_a_timer = false;
        self.ch_b_right = false;
        self.ch_b_left = false;
        self.ch_b_timer = false;
        self.enable = false;

        if self.sample_interval != DEFAULT_SAMPLE_INTERVAL {
            self.sample_interval = DEFAULT_SAMPLE_INTERVAL;
            host.audio_rate_changed((GBA_ARM7TDMI_FREQUENCY / self.sample_interval) as u32);
        }
        self.psg.sample_interval = self.sample_interval;
    }

    /// `GBAAudioScheduleFifoDma`, operating on a DMA descriptor snapshot. Returns `false` for
    /// an invalid FIFO destination (the C original logs and leaves the descriptor modified).
    pub fn schedule_fifo_dma(&mut self, number: i32, info: &mut DmaFifo) -> bool {
        info.reg = set_field_u16(info.reg, 5, 2, GBA_DMA_FIXED);
        info.reg = set_field_u16(info.reg, 10, 1, 1);
        info.dest_offset = 0;
        // The width was just forced to 32-bit, but sourceOffset was cached at CNT_HI write
        // time from the width the game programmed. Rescale it, keeping the direction.
        if info.source_offset > 0 {
            info.source_offset = 4;
        } else if info.source_offset < 0 {
            info.source_offset = -4;
        }
        match info.dest {
            dest if dest == GBA_BASE_IO | GBA_REG_FIFO_A_LO => {
                self.ch_a.dma_source = number;
                true
            }
            dest if dest == GBA_BASE_IO | GBA_REG_FIFO_B_LO => {
                self.ch_b.dma_source = number;
                true
            }
            _ => false,
        }
    }

    /// `GBAAudioWriteSOUND1CNT_LO`.
    pub fn write_sound1cnt_lo<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr10(host, value as u8);
    }

    /// `GBAAudioWriteSOUND1CNT_HI`.
    pub fn write_sound1cnt_hi<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr11(host, value as u8);
        self.psg.write_nr12(host, (value >> 8) as u8);
    }

    /// `GBAAudioWriteSOUND1CNT_X`.
    pub fn write_sound1cnt_x<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr13(host, value as u8);
        self.psg.write_nr14(host, (value >> 8) as u8);
    }

    /// `GBAAudioWriteSOUND2CNT_LO`.
    pub fn write_sound2cnt_lo<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr21(host, value as u8);
        self.psg.write_nr22(host, (value >> 8) as u8);
    }

    /// `GBAAudioWriteSOUND2CNT_HI`.
    pub fn write_sound2cnt_hi<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr23(host, value as u8);
        self.psg.write_nr24(host, (value >> 8) as u8);
    }

    /// `GBAAudioWriteSOUND3CNT_LO`.
    pub fn write_sound3cnt_lo<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.ch3.size = bit_u16(value, 5);
        self.psg.ch3.bank = bit_u16(value, 6);
        self.psg.write_nr30(host, value as u8);
    }

    /// `GBAAudioWriteSOUND3CNT_HI`.
    pub fn write_sound3cnt_hi<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr31(host, value as u8);
        self.psg.ch3.volume = i32::from(field_u16(value >> 8, 5, 3));
    }

    /// `GBAAudioWriteSOUND3CNT_X`.
    pub fn write_sound3cnt_x<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr33(host, value as u8);
        self.psg.write_nr34(host, (value >> 8) as u8);
    }

    /// `GBAAudioWriteSOUND4CNT_LO`.
    pub fn write_sound4cnt_lo<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr41(host, value as u8);
        self.psg.write_nr42(host, (value >> 8) as u8);
    }

    /// `GBAAudioWriteSOUND4CNT_HI`.
    pub fn write_sound4cnt_hi<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr43(host, value as u8);
        self.psg.write_nr44(host, (value >> 8) as u8);
    }

    /// `GBAAudioWriteSOUNDCNT_LO`.
    pub fn write_soundcnt_lo<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.psg.write_nr50(host, value as u8);
        self.psg.write_nr51(host, (value >> 8) as u8);
    }

    /// `GBAAudioWriteSOUNDCNT_HI`.
    pub fn write_soundcnt_hi(&mut self, value: u16) {
        self.volume = field_u16(value, 0, 2) as u8;
        self.volume_ch_a = bit_u16(value, 2);
        self.volume_ch_b = bit_u16(value, 3);
        self.ch_a_right = bit_u16(value, 8);
        self.ch_a_left = bit_u16(value, 9);
        self.ch_a_timer = bit_u16(value, 10);
        self.ch_b_right = bit_u16(value, 12);
        self.ch_b_left = bit_u16(value, 13);
        self.ch_b_timer = bit_u16(value, 14);
        if bit_u16(value, 11) {
            self.ch_a.fifo_write = 0;
            self.ch_a.fifo_read = 0;
        }
        if bit_u16(value, 15) {
            self.ch_b.fifo_write = 0;
            self.ch_b.fifo_read = 0;
        }
    }

    /// `GBAAudioWriteSOUNDCNT_X`.
    pub fn write_soundcnt_x<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        self.sample(host.current_time());
        self.enable = bit_u16(value, 7);
        self.psg.write_nr52(host, value as u8);
        if !self.enable {
            for address in (0x060..0x082).step_by(2) {
                host.write_io16(address >> 1, 0);
            }
            self.psg.ch3.size = false;
            self.psg.ch3.bank = false;
            self.psg.ch3.volume = 0;
            self.volume = 0;
            self.volume_ch_a = false;
            self.volume_ch_b = false;
            let high = host.read_io16(REG_SOUNDCNT_HI_INDEX) & 0xFF00;
            host.write_io16(REG_SOUNDCNT_HI_INDEX, high);
        }
    }

    /// `GBAAudioWriteSOUNDBIAS`.
    pub fn write_soundbias<H: AudioHost>(&mut self, host: &mut H, value: u16) {
        let mut timestamp = host.current_time();
        self.sample(timestamp);
        self.soundbias = value;
        let resolution = self.resolution();
        let old_interval = self.sample_interval;
        self.sample_interval = 0x200 >> resolution;
        if old_interval != self.sample_interval {
            timestamp = timestamp.wrapping_sub(self.last_sample);
            self.sample_index = (timestamp >> (9 - resolution)) as u32;
            if self.sample_index >= GBA_MAX_SAMPLES as u32 {
                self.sample_index = 0;
            }
            host.audio_rate_changed((GBA_ARM7TDMI_FREQUENCY / self.sample_interval) as u32);
        }
    }

    /// `GBAAudioWriteWaveRAM`.
    pub fn write_wave_ram<H: AudioHost>(&mut self, host: &mut H, address: usize, value: u32) {
        let mut bank = usize::from(!self.psg.ch3.bank);
        // With the audio hardware off, bank 0 is treated as selected, so writes hit bank 1.
        if !self.enable {
            bank = 1;
        }
        self.psg.run(host.current_time(), 0x4);
        self.psg.ch3.wavedata32[address | (bank * 4)] = value;
    }

    /// `GBAAudioReadWaveRAM`.
    pub fn read_wave_ram<H: AudioHost>(&mut self, host: &mut H, address: usize) -> u32 {
        let mut bank = usize::from(!self.psg.ch3.bank);
        if !self.enable {
            bank = 1;
        }
        self.psg.run(host.current_time(), 0x4);
        self.psg.ch3.wavedata32[address | (bank * 4)]
    }

    /// `GBAAudioWriteFIFO`.
    pub fn write_fifo(&mut self, address: u32, value: u32) -> u32 {
        let channel = match address {
            GBA_REG_FIFO_A_LO => &mut self.ch_a,
            GBA_REG_FIFO_B_LO => &mut self.ch_b,
            _ => return value,
        };
        channel.fifo[channel.fifo_write as usize] = value;
        channel.fifo_write += 1;
        if channel.fifo_write == GBA_AUDIO_FIFO_SIZE as i32 {
            channel.fifo_write = 0;
        }
        channel.fifo[channel.fifo_write as usize]
    }

    fn fifo_channel(&mut self, fifo_id: i32) -> Option<&mut FifoChannel> {
        match fifo_id {
            0 => Some(&mut self.ch_a),
            1 => Some(&mut self.ch_b),
            _ => None,
        }
    }

    /// `GBAAudioSampleFIFO`.
    pub fn sample_fifo<H: AudioHost>(&mut self, host: &mut H, fifo_id: i32, cycles: i32) {
        let Some(probe) = self.fifo_channel(fifo_id) else {
            return;
        };
        let fifo_size = fifo_size(probe);
        let dma_source = probe.dma_source;

        if GBA_AUDIO_FIFO_SIZE as i32 - fifo_size > 4
            && dma_source > 0
            && let Some(mut dma) = host.dma_fifo(dma_source)
            && dma.timing() == GBA_DMA_TIMING_CUSTOM
        {
            dma.when = (host.current_time() as u32).wrapping_sub(cycles as u32);
            dma.next_count = 4;
            host.recalculate_dma_cycles();
            self.schedule_fifo_dma(dma_source, &mut dma);
            host.set_dma_fifo(dma_source, dma);
            host.dma_update();
        }

        let resolution = self.resolution();
        let bits = 2 << resolution;
        let mut until = host.until(AudioEvent::Sample).wrapping_sub(1);
        until = until.wrapping_add(1 << (9 - resolution));
        until >>= 9 - resolution;
        if bits < until {
            until = bits;
        }

        let channel = self.fifo_channel(fifo_id).expect("validated FIFO id");
        if channel.internal_remaining == 0 && fifo_size != 0 {
            channel.internal_sample = channel.fifo[channel.fifo_read as usize];
            channel.internal_remaining = 4;
            channel.fifo_read += 1;
            if channel.fifo_read == GBA_AUDIO_FIFO_SIZE as i32 {
                channel.fifo_read = 0;
            }
        }

        let start = bits - until;
        if start >= 0 {
            for i in start..bits {
                channel.samples[i as usize] = channel.internal_sample as u8 as i8;
            }
        }
        if channel.internal_remaining != 0 {
            channel.internal_sample >>= 8;
            channel.internal_remaining -= 1;
        }
    }

    /// `_applyBias`.
    #[must_use]
    pub fn apply_bias(&self, sample: i32) -> i32 {
        let bias = i32::from(self.soundbias & 0x3FF);
        let mut sample = sample + bias;
        if sample >= 0x400 {
            sample = 0x3FF;
        } else if sample < 0 {
            sample = 0;
        }
        ((sample - bias) * self.master_volume * 3) >> 4
    }

    /// `GBAAudioSample`.
    pub fn sample(&mut self, timestamp: i32) {
        let mut timestamp = timestamp.wrapping_sub(self.last_sample);
        timestamp =
            timestamp.wrapping_sub((self.sample_index as i32).wrapping_mul(self.sample_interval));

        let max_sample = 2 << self.resolution();
        let mut sample = self.sample_index as i32;
        while timestamp >= self.sample_interval && sample < max_sample {
            let psg_shift = 4 - i32::from(self.volume);
            let psg_timestamp = sample
                .wrapping_mul(self.sample_interval)
                .wrapping_add(self.last_sample);
            self.psg.run(psg_timestamp, 0xF);
            let (psg_left, psg_right) = self.psg.sample_psg();
            let mut left = ((psg_left as i32) >> psg_shift) as i16;
            let mut right = ((psg_right as i32) >> psg_shift) as i16;

            if !self.force_disable_ch_a {
                let fifo_shift = i32::from(!self.volume_ch_a);
                let sample_a = i32::from(self.ch_a.samples[sample as usize]) << 2;
                let sample_a = sample_a >> fifo_shift;
                if self.ch_a_left {
                    left = left.wrapping_add(sample_a as i16);
                }
                if self.ch_a_right {
                    right = right.wrapping_add(sample_a as i16);
                }
            }
            if !self.force_disable_ch_b {
                let fifo_shift = i32::from(!self.volume_ch_b);
                let sample_b = i32::from(self.ch_b.samples[sample as usize]) << 2;
                let sample_b = sample_b >> fifo_shift;
                if self.ch_b_left {
                    left = left.wrapping_add(sample_b as i16);
                }
                if self.ch_b_right {
                    right = right.wrapping_add(sample_b as i16);
                }
            }

            self.current_samples[sample as usize] = StereoSample::new(
                self.apply_bias(i32::from(left)) as i16,
                self.apply_bias(i32::from(right)) as i16,
            );
            sample += 1;
            timestamp = timestamp.wrapping_sub(self.sample_interval);
        }

        self.sample_index = sample as u32;
        if sample == max_sample {
            self.last_sample = self.last_sample.wrapping_add(SAMPLE_INTERVAL);
            self.sample_index = 0;
        }
    }

    /// `_sample`: the GBA sample event callback.
    pub fn on_sample_event<H: AudioHost>(&mut self, host: &mut H, cycles_late: u32) {
        self.sample(host.current_time().wrapping_sub(cycles_late as i32));

        let samples = (2 << self.resolution()) as usize;
        let fill_a = self.ch_a.samples[samples - 1];
        self.ch_a.samples = [fill_a; GBA_MAX_SAMPLES];
        let fill_b = self.ch_b.samples[samples - 1];
        self.ch_b.samples = [fill_b; GBA_MAX_SAMPLES];

        host.push_audio(&self.current_samples[..samples]);
        for frame in &self.current_samples[..samples] {
            host.post_audio_frame(frame.left, frame.right);
        }
        // The C original only calls this when a stream is attached and enough audio has been
        // queued; the host owns both checks.
        if host.audio_buffer_available() >= self.samples {
            host.post_audio_buffer(host.audio_buffer_available());
        }
        if !host.produce_audio() {
            host.interrupt();
        }
        host.schedule(
            AudioEvent::Sample,
            (SAMPLE_INTERVAL as u32).wrapping_sub(cycles_late) as i32,
        );
    }

    /// `_updateFrame`: the PSG frame-sequencer event callback.
    pub fn on_frame_event<H: AudioHost>(&mut self, host: &mut H, cycles_late: u32) {
        self.sample(host.current_time());
        host.schedule(
            AudioEvent::Frame,
            ((PSG_TIMING_FACTOR * FRAME_CYCLES) as u32).wrapping_sub(cycles_late) as i32,
        );
        self.psg.update_frame(host);
    }

    /// Dispatch an event by kind.
    pub fn on_event<H: AudioHost>(&mut self, host: &mut H, event: AudioEvent, cycles_late: u32) {
        match event {
            AudioEvent::Frame => self.on_frame_event(host, cycles_late),
            AudioEvent::Sample => self.on_sample_event(host, cycles_late),
        }
    }

    /// `GBARegisterSOUNDBIASGetResolution`.
    #[must_use]
    pub const fn resolution(&self) -> i32 {
        ((self.soundbias >> 14) & 3) as i32
    }
}

fn fifo_size(channel: &FifoChannel) -> i32 {
    if channel.fifo_write >= channel.fifo_read {
        channel.fifo_write - channel.fifo_read
    } else {
        GBA_AUDIO_FIFO_SIZE as i32 - channel.fifo_read + channel.fifo_write
    }
}
