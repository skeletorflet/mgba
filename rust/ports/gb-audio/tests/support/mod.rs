//! FFI harness: the C oracle in `oracle.c` and a Rust [`AudioHost`] that mirrors the same
//! machine (time, IO page, ring buffer, stream and sync hooks).

use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::zeroed;

use gb_audio::{Audio, AudioHost, AudioStyle, StereoSample};

const ORACLE_MAX_FRAME_CALLS: usize = 131_072;
const ORACLE_MAX_BUFFER_CALLS: usize = 4_096;
const AUDIO_BUFFER_CAPACITY: usize = 0x4000;

/// Mirror of `struct OracleAudioState` in `tests/support/oracle.c`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OracleAudioState {
    pub ch1_sweep_shift: i32,
    pub ch1_sweep_time: i32,
    pub ch1_sweep_step: i32,
    pub ch1_sweep_direction: i32,
    pub ch1_sweep_enable: i32,
    pub ch1_sweep_occurred: i32,
    pub ch1_sweep_real_frequency: i32,
    pub ch1_env_length: i32,
    pub ch1_env_duty: i32,
    pub ch1_env_step_time: i32,
    pub ch1_env_initial_volume: i32,
    pub ch1_env_current_volume: i32,
    pub ch1_env_direction: i32,
    pub ch1_env_dead: i32,
    pub ch1_env_next_step: i32,
    pub ch1_frequency: i32,
    pub ch1_length: i32,
    pub ch1_stop: i32,
    pub ch1_last_update: i32,
    pub ch1_index: i32,
    pub ch1_sample: i32,
    pub ch2_sweep_shift: i32,
    pub ch2_sweep_time: i32,
    pub ch2_sweep_step: i32,
    pub ch2_sweep_direction: i32,
    pub ch2_sweep_enable: i32,
    pub ch2_sweep_occurred: i32,
    pub ch2_sweep_real_frequency: i32,
    pub ch2_env_length: i32,
    pub ch2_env_duty: i32,
    pub ch2_env_step_time: i32,
    pub ch2_env_initial_volume: i32,
    pub ch2_env_current_volume: i32,
    pub ch2_env_direction: i32,
    pub ch2_env_dead: i32,
    pub ch2_env_next_step: i32,
    pub ch2_frequency: i32,
    pub ch2_length: i32,
    pub ch2_stop: i32,
    pub ch2_last_update: i32,
    pub ch2_index: i32,
    pub ch2_sample: i32,
    pub ch3_size: i32,
    pub ch3_bank: i32,
    pub ch3_enable: i32,
    pub ch3_sample: i32,
    pub ch3_volume: i32,
    pub ch3_rate: i32,
    pub ch3_stop: i32,
    pub ch3_window: i32,
    pub ch3_readable: i32,
    pub ch3_next_update: i32,
    pub ch3_length: u32,
    pub ch3_wavedata: [u8; 16],
    pub ch4_env_length: i32,
    pub ch4_env_duty: i32,
    pub ch4_env_step_time: i32,
    pub ch4_env_initial_volume: i32,
    pub ch4_env_current_volume: i32,
    pub ch4_env_direction: i32,
    pub ch4_env_dead: i32,
    pub ch4_env_next_step: i32,
    pub ch4_ratio: i32,
    pub ch4_frequency: i32,
    pub ch4_power: i32,
    pub ch4_stop: i32,
    pub ch4_length: i32,
    pub ch4_n_samples: i32,
    pub ch4_samples: i32,
    pub ch4_sample: i32,
    pub ch4_lfsr: u32,
    pub ch4_last_event: u32,
    pub volume_right: i32,
    pub volume_left: i32,
    pub ch_right: [i32; 4],
    pub ch_left: [i32; 4],
    pub playing: [i32; 4],
    pub frame: i32,
    pub skip_frame: i32,
    pub sample_interval: i32,
    pub style: i32,
    pub timing_factor: i32,
    pub last_sample: i32,
    pub sample_index: i32,
    pub cap_left: i32,
    pub cap_right: i32,
    pub current_samples: [i16; 64],
    pub enable: i32,
    pub samples: u32,
    pub force_disable_ch: [i32; 4],
    pub master_volume: i32,
    pub io: [u8; 128],
    pub timer_internal_div: u32,
    pub double_speed: u32,
    pub model: u32,
    pub current_time: i32,
    pub next_event: i32,
    pub sample_when: i32,
    pub sample_scheduled: i32,
    pub buffer_available: u32,
    pub frame_call_count: u32,
    pub buffer_call_count: u32,
    pub produce_count: u32,
    pub consume_count: u32,
    pub lock_count: u32,
    pub interrupt_count: u32,
    pub produce_result: i32,
    pub stream_present: i32,
    pub stream_frame: i32,
    pub stream_buffer: i32,
}

unsafe extern "C" {
    fn oracle_audio_new(style: i32, model: i32, samples: u32) -> *mut c_void;
    fn oracle_audio_free(handle: *mut c_void);
    fn oracle_audio_reset(handle: *mut c_void);
    fn oracle_audio_resize_buffer(handle: *mut c_void, samples: u32);
    fn oracle_audio_set_machine(
        handle: *mut c_void,
        internal_div: u32,
        double_speed: u32,
        model: i32,
    );
    fn oracle_audio_set_stream(handle: *mut c_void, present: i32, frame: i32, buffer: i32);
    fn oracle_audio_set_produce(handle: *mut c_void, result: i32);
    fn oracle_audio_write(handle: *mut c_void, address: u32, value: u8);
    fn oracle_audio_read(handle: *mut c_void, address: u32) -> u8;
    fn oracle_audio_update_frame(handle: *mut c_void);
    fn oracle_audio_tick(handle: *mut c_void, cycles: i32) -> i32;
    fn oracle_audio_next_event(handle: *mut c_void) -> i32;
    fn oracle_audio_until_sample(handle: *mut c_void) -> i32;
    fn oracle_audio_sample_scheduled(handle: *mut c_void) -> i32;
    fn oracle_audio_buffer_dump(handle: *mut c_void, out: *mut i16, max_frames: usize) -> usize;
    fn oracle_audio_frame_calls(handle: *mut c_void, out: *mut i16, max_calls: usize) -> usize;
    fn oracle_audio_buffer_calls(handle: *mut c_void, out: *mut u32, max_calls: usize) -> usize;
    fn oracle_audio_get_state(handle: *mut c_void, out: *mut OracleAudioState);
}

fn style_value(style: AudioStyle) -> i32 {
    // GB_AUDIO_MGB aliases GB_AUDIO_DMG, so CGB=1, AGB=2, GBA=3.
    match style {
        AudioStyle::Dmg => 0,
        AudioStyle::Cgb => 1,
        AudioStyle::Agb => 2,
        AudioStyle::Gba => 3,
    }
}

/// SplitMix64, deterministic and cheap.
pub struct Rng(u64);

impl Rng {
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn range(&mut self, n: u32) -> u32 {
        (self.next_u64() % u64::from(n)) as u32
    }

    pub fn next_u8(&mut self) -> u8 {
        self.next_u64() as u8
    }
}

/// The Rust side of the machine.
pub struct Host {
    pub time: i32,
    pub sample_when: i32,
    pub sample_scheduled: bool,
    pub io: [u8; 128],
    pub model: u32,
    pub double_speed: u32,
    pub internal_div: u32,
    pub buffer: VecDeque<StereoSample>,
    pub stream_present: bool,
    pub stream_frame: bool,
    pub stream_buffer: bool,
    pub frame_calls: Vec<(i16, i16)>,
    pub buffer_calls: Vec<usize>,
    pub produce_result: bool,
    pub produce_count: u32,
    pub consume_count: u32,
    pub lock_count: u32,
    pub interrupt_count: u32,
}

impl Host {
    fn new(model: u32) -> Self {
        Self {
            time: 0,
            sample_when: 0,
            sample_scheduled: false,
            io: [0; 128],
            model,
            double_speed: 0,
            internal_div: 0,
            buffer: VecDeque::new(),
            stream_present: true,
            stream_frame: true,
            stream_buffer: true,
            frame_calls: Vec::new(),
            buffer_calls: Vec::new(),
            produce_result: true,
            produce_count: 0,
            consume_count: 0,
            lock_count: 0,
            interrupt_count: 0,
        }
    }

    pub fn next_event(&self) -> i32 {
        if self.sample_scheduled {
            self.sample_when.wrapping_sub(self.time)
        } else {
            i32::MAX
        }
    }
}

impl AudioHost for Host {
    fn current_time(&self) -> i32 {
        self.time
    }

    fn schedule_sample(&mut self, cycles: i32) {
        self.sample_when = self.time.wrapping_add(cycles);
        self.sample_scheduled = true;
    }

    fn deschedule_sample(&mut self) {
        self.sample_scheduled = false;
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io[usize::from(register)]
    }

    fn write_io(&mut self, register: u8, value: u8) {
        self.io[usize::from(register)] = value;
    }

    fn model(&self) -> u32 {
        self.model
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn timer_internal_div(&self) -> u32 {
        self.internal_div
    }

    fn push_audio(&mut self, samples: &[StereoSample]) {
        while self.buffer.len() + samples.len() > AUDIO_BUFFER_CAPACITY {
            self.buffer.pop_front();
        }
        self.buffer.extend(samples.iter().copied());
    }

    fn clear_audio_buffer(&mut self) {
        self.buffer.clear();
    }

    fn audio_buffer_available(&self) -> usize {
        self.buffer.len()
    }

    fn lock_audio(&mut self) {
        self.lock_count += 1;
    }

    fn consume_audio(&mut self) {
        self.consume_count += 1;
    }

    fn has_stream(&self) -> bool {
        self.stream_present
    }

    fn posts_audio_frame(&self) -> bool {
        self.stream_frame
    }

    fn posts_audio_buffer(&self) -> bool {
        self.stream_buffer
    }

    fn post_audio_frame(&mut self, left: i16, right: i16) {
        if self.frame_calls.len() < ORACLE_MAX_FRAME_CALLS {
            self.frame_calls.push((left, right));
        }
    }

    fn post_audio_buffer(&mut self, available: usize) {
        if self.buffer_calls.len() < ORACLE_MAX_BUFFER_CALLS {
            self.buffer_calls.push(available);
        }
    }

    fn produce_audio(&mut self) -> bool {
        self.produce_count += 1;
        self.produce_result
    }

    fn interrupt(&mut self) {
        self.interrupt_count += 1;
    }
}

/// A paired Rust/C fixture. Both sides start from a fresh reset.
pub struct Fixture {
    handle: *mut c_void,
    pub host: Host,
    pub audio: Audio,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_audio_free(self.handle) };
    }
}

impl Fixture {
    pub fn new(style: AudioStyle, model: u32, samples: usize) -> Self {
        let handle = unsafe { oracle_audio_new(style_value(style), model as i32, samples as u32) };
        assert!(!handle.is_null(), "oracle allocation failed");
        let mut host = Host::new(model);
        let mut audio = Audio::new(samples, style);
        audio.reset(&mut host);
        Self {
            handle,
            host,
            audio,
        }
    }

    pub fn reset(&mut self) {
        unsafe { oracle_audio_reset(self.handle) };
        // The C reset leaves the machine (time, IO page, stream flags) untouched.
        self.audio.reset(&mut self.host);
    }

    pub fn set_machine(&mut self, internal_div: u32, double_speed: u32, model: u32) {
        unsafe { oracle_audio_set_machine(self.handle, internal_div, double_speed, model as i32) };
        self.host.internal_div = internal_div;
        self.host.double_speed = double_speed;
        self.host.model = model;
    }

    pub fn set_stream(&mut self, present: bool, frame: bool, buffer: bool) {
        unsafe {
            oracle_audio_set_stream(
                self.handle,
                i32::from(present),
                i32::from(frame),
                i32::from(buffer),
            );
        }
        self.host.stream_present = present;
        self.host.stream_frame = frame;
        self.host.stream_buffer = buffer;
    }

    pub fn set_produce(&mut self, result: bool) {
        unsafe { oracle_audio_set_produce(self.handle, i32::from(result)) };
        self.host.produce_result = result;
    }

    pub fn resize_buffer(&mut self, samples: usize) {
        unsafe { oracle_audio_resize_buffer(self.handle, samples as u32) };
        self.audio.resize_buffer(&mut self.host, samples);
    }

    pub fn write(&mut self, address: u8, value: u8) {
        unsafe { oracle_audio_write(self.handle, u32::from(address), value) };
        self.audio.write_register(&mut self.host, address, value);
    }

    pub fn read(&mut self, address: u8) -> u8 {
        let c = unsafe { oracle_audio_read(self.handle, u32::from(address)) };
        let r = self.audio.read_register(&mut self.host, address);
        assert_eq!(c, r, "read FF{address:02X}");
        r
    }

    pub fn update_frame(&mut self) {
        unsafe { oracle_audio_update_frame(self.handle) };
        self.audio.update_frame(&mut self.host);
    }

    pub fn tick(&mut self, cycles: i32) {
        unsafe { oracle_audio_tick(self.handle, cycles) };
        self.host.time = self.host.time.wrapping_add(cycles);
        loop {
            if !self.host.sample_scheduled || self.host.sample_when > self.host.time {
                break;
            }
            let late = self.host.time.wrapping_sub(self.host.sample_when) as u32;
            self.host.sample_scheduled = false;
            self.audio.on_sample_event(&mut self.host, late);
        }
    }

    /// C's `mTimingNextEvent` / `mTimingUntil(sampleEvent)` values, for schedule checks.
    pub fn oracle_until_sample(&self) -> i32 {
        unsafe { oracle_audio_until_sample(self.handle) }
    }

    pub fn oracle_sample_scheduled(&self) -> bool {
        unsafe { oracle_audio_sample_scheduled(self.handle) != 0 }
    }

    pub fn oracle_next_event(&self) -> i32 {
        unsafe { oracle_audio_next_event(self.handle) }
    }

    fn oracle_state(&self) -> OracleAudioState {
        let mut state: OracleAudioState = unsafe { zeroed() };
        unsafe { oracle_audio_get_state(self.handle, &mut state) };
        state
    }

    fn rust_state(&self) -> OracleAudioState {
        let audio = &self.audio;
        let host = &self.host;
        let mut state: OracleAudioState = unsafe { zeroed() };

        state.ch1_sweep_shift = audio.ch1.sweep.shift;
        state.ch1_sweep_time = audio.ch1.sweep.time;
        state.ch1_sweep_step = audio.ch1.sweep.step;
        state.ch1_sweep_direction = i32::from(audio.ch1.sweep.direction);
        state.ch1_sweep_enable = i32::from(audio.ch1.sweep.enable);
        state.ch1_sweep_occurred = i32::from(audio.ch1.sweep.occurred);
        state.ch1_sweep_real_frequency = audio.ch1.sweep.real_frequency;
        state.ch1_env_length = audio.ch1.envelope.length;
        state.ch1_env_duty = audio.ch1.envelope.duty;
        state.ch1_env_step_time = audio.ch1.envelope.step_time;
        state.ch1_env_initial_volume = audio.ch1.envelope.initial_volume;
        state.ch1_env_current_volume = audio.ch1.envelope.current_volume;
        state.ch1_env_direction = i32::from(audio.ch1.envelope.direction);
        state.ch1_env_dead = audio.ch1.envelope.dead;
        state.ch1_env_next_step = audio.ch1.envelope.next_step;
        state.ch1_frequency = audio.ch1.control.frequency;
        state.ch1_length = audio.ch1.control.length;
        state.ch1_stop = i32::from(audio.ch1.control.stop);
        state.ch1_last_update = audio.ch1.last_update;
        state.ch1_index = i32::from(audio.ch1.index);
        state.ch1_sample = i32::from(audio.ch1.sample);

        state.ch2_sweep_shift = audio.ch2.sweep.shift;
        state.ch2_sweep_time = audio.ch2.sweep.time;
        state.ch2_sweep_step = audio.ch2.sweep.step;
        state.ch2_sweep_direction = i32::from(audio.ch2.sweep.direction);
        state.ch2_sweep_enable = i32::from(audio.ch2.sweep.enable);
        state.ch2_sweep_occurred = i32::from(audio.ch2.sweep.occurred);
        state.ch2_sweep_real_frequency = audio.ch2.sweep.real_frequency;
        state.ch2_env_length = audio.ch2.envelope.length;
        state.ch2_env_duty = audio.ch2.envelope.duty;
        state.ch2_env_step_time = audio.ch2.envelope.step_time;
        state.ch2_env_initial_volume = audio.ch2.envelope.initial_volume;
        state.ch2_env_current_volume = audio.ch2.envelope.current_volume;
        state.ch2_env_direction = i32::from(audio.ch2.envelope.direction);
        state.ch2_env_dead = audio.ch2.envelope.dead;
        state.ch2_env_next_step = audio.ch2.envelope.next_step;
        state.ch2_frequency = audio.ch2.control.frequency;
        state.ch2_length = audio.ch2.control.length;
        state.ch2_stop = i32::from(audio.ch2.control.stop);
        state.ch2_last_update = audio.ch2.last_update;
        state.ch2_index = i32::from(audio.ch2.index);
        state.ch2_sample = i32::from(audio.ch2.sample);

        state.ch3_size = i32::from(audio.ch3.size);
        state.ch3_bank = i32::from(audio.ch3.bank);
        state.ch3_enable = i32::from(audio.ch3.enable);
        state.ch3_sample = i32::from(audio.ch3.sample);
        state.ch3_length = audio.ch3.length;
        state.ch3_volume = audio.ch3.volume;
        state.ch3_rate = audio.ch3.rate;
        state.ch3_stop = i32::from(audio.ch3.stop);
        state.ch3_window = audio.ch3.window;
        state.ch3_readable = i32::from(audio.ch3.readable);
        state.ch3_next_update = audio.ch3.next_update;
        for (i, byte) in state.ch3_wavedata.iter_mut().enumerate() {
            *byte = audio.ch3.wave_byte(i);
        }

        state.ch4_env_length = audio.ch4.envelope.length;
        state.ch4_env_duty = audio.ch4.envelope.duty;
        state.ch4_env_step_time = audio.ch4.envelope.step_time;
        state.ch4_env_initial_volume = audio.ch4.envelope.initial_volume;
        state.ch4_env_current_volume = audio.ch4.envelope.current_volume;
        state.ch4_env_direction = i32::from(audio.ch4.envelope.direction);
        state.ch4_env_dead = audio.ch4.envelope.dead;
        state.ch4_env_next_step = audio.ch4.envelope.next_step;
        state.ch4_ratio = audio.ch4.ratio;
        state.ch4_frequency = audio.ch4.frequency;
        state.ch4_power = i32::from(audio.ch4.power);
        state.ch4_stop = i32::from(audio.ch4.stop);
        state.ch4_length = audio.ch4.length;
        state.ch4_n_samples = audio.ch4.n_samples;
        state.ch4_samples = audio.ch4.samples;
        state.ch4_sample = i32::from(audio.ch4.sample);
        state.ch4_lfsr = audio.ch4.lfsr;
        state.ch4_last_event = audio.ch4.last_event;

        state.volume_right = i32::from(audio.volume_right);
        state.volume_left = i32::from(audio.volume_left);
        state.ch_right = [
            i32::from(audio.ch1_right),
            i32::from(audio.ch2_right),
            i32::from(audio.ch3_right),
            i32::from(audio.ch4_right),
        ];
        state.ch_left = [
            i32::from(audio.ch1_left),
            i32::from(audio.ch2_left),
            i32::from(audio.ch3_left),
            i32::from(audio.ch4_left),
        ];
        state.playing = [
            i32::from(audio.playing_ch1),
            i32::from(audio.playing_ch2),
            i32::from(audio.playing_ch3),
            i32::from(audio.playing_ch4),
        ];
        state.frame = audio.frame;
        state.skip_frame = i32::from(audio.skip_frame);
        state.sample_interval = audio.sample_interval;
        state.style = style_value(audio.style);
        state.timing_factor = audio.timing_factor;
        state.last_sample = audio.last_sample;
        state.sample_index = audio.sample_index;
        state.cap_left = audio.cap_left;
        state.cap_right = audio.cap_right;
        for (i, sample) in audio.current_samples.iter().enumerate() {
            state.current_samples[i * 2] = sample.left;
            state.current_samples[i * 2 + 1] = sample.right;
        }
        state.enable = i32::from(audio.enable);
        state.samples = audio.samples as u32;
        for (i, force) in audio.force_disable_ch.iter().enumerate() {
            state.force_disable_ch[i] = i32::from(*force);
        }
        state.master_volume = audio.master_volume;

        state.io = host.io;
        state.timer_internal_div = host.internal_div;
        state.double_speed = host.double_speed;
        state.model = host.model;

        state.current_time = host.time;
        state.next_event = host.next_event();
        state.sample_when = host.sample_when;
        state.sample_scheduled = i32::from(host.sample_scheduled);
        state.buffer_available = host.buffer.len() as u32;

        state.frame_call_count = host.frame_calls.len() as u32;
        state.buffer_call_count = host.buffer_calls.len() as u32;
        state.produce_count = host.produce_count;
        state.consume_count = host.consume_count;
        state.lock_count = host.lock_count;
        state.interrupt_count = host.interrupt_count;
        state.produce_result = i32::from(host.produce_result);
        state.stream_present = i32::from(host.stream_present);
        state.stream_frame = i32::from(host.stream_frame);
        state.stream_buffer = i32::from(host.stream_buffer);
        state
    }

    fn oracle_buffer(&self, available: usize) -> Vec<i16> {
        let mut out = vec![0i16; available * 2];
        let frames = unsafe { oracle_audio_buffer_dump(self.handle, out.as_mut_ptr(), available) };
        out.truncate(frames * 2);
        out
    }

    fn oracle_frame_calls(&self, count: usize) -> Vec<(i16, i16)> {
        let mut out = vec![0i16; count * 2];
        let frames = unsafe { oracle_audio_frame_calls(self.handle, out.as_mut_ptr(), count) };
        out.truncate(frames * 2);
        out.as_chunks::<2>()
            .0
            .iter()
            .map(|pair| (pair[0], pair[1]))
            .collect()
    }

    fn oracle_buffer_calls(&self, count: usize) -> Vec<usize> {
        let mut out = vec![0u32; count];
        let got = unsafe { oracle_audio_buffer_calls(self.handle, out.as_mut_ptr(), count) };
        out.truncate(got);
        out.into_iter().map(|value| value as usize).collect()
    }

    fn rust_buffer(&self) -> Vec<i16> {
        let mut out = Vec::with_capacity(self.host.buffer.len() * 2);
        for sample in &self.host.buffer {
            out.push(sample.left);
            out.push(sample.right);
        }
        out
    }

    /// Compare the complete C state, the audio ring buffer and the stream call logs.
    pub fn assert_state(&self, label: &str) {
        let c = self.oracle_state();
        let r = self.rust_state();
        assert_eq!(c, r, "state mismatch: {label}");
        // `mTimingUntil` reports the stale deadline even when the event is descheduled.
        assert_eq!(
            self.oracle_until_sample(),
            self.host.sample_when.wrapping_sub(self.host.time),
            "until sample: {label}"
        );
        assert_eq!(
            self.oracle_sample_scheduled(),
            self.host.sample_scheduled,
            "scheduled: {label}"
        );
        assert_eq!(
            self.oracle_next_event(),
            self.host.next_event(),
            "next event: {label}"
        );
        assert_eq!(
            self.oracle_buffer(c.buffer_available as usize),
            self.rust_buffer(),
            "buffer: {label}"
        );

        let frame_count = c.frame_call_count as usize;
        assert_eq!(
            self.oracle_frame_calls(frame_count),
            self.host.frame_calls,
            "postAudioFrame calls: {label}"
        );
        let buffer_count = c.buffer_call_count as usize;
        assert_eq!(
            self.oracle_buffer_calls(buffer_count),
            self.host.buffer_calls,
            "postAudioBuffer calls: {label}"
        );
    }
}
