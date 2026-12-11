//! Differential tests for the GBA audio port against `src/gba/audio.c` + `src/gb/audio.c`.
//!
//! Each test drives the Rust [`Audio`] and the C original through the same sequence of register
//! writes, FIFO accesses, DMA descriptors and timing advances. The C timing scheduler, audio
//! buffer and circle buffer are the real mGBA implementations, so only the documented
//! emulator-core seams (DMA update, sync and stream callbacks) are stubbed.
//!
//! At every checkpoint the whole register state is compared, along with the emitted sample
//! buffer, the postAudioFrame/postAudioBuffer/audioRateChanged hooks, DMA descriptor mutations
//! and the core audio ring buffer contents.

use std::collections::VecDeque;
use std::ffi::{c_int, c_void};

use gba_audio::{
    Audio, AudioEvent, AudioHost, DmaFifo, GBA_AUDIO_SAMPLES, REG_SOUNDCNT_HI_INDEX, StereoSample,
};

const ORACLE_MAX_FRAME_CALLS: usize = 65536;
const ORACLE_MAX_BUFFER_CALLS: usize = 16384;
const ORACLE_MAX_RATES: usize = 64;
const AUDIO_BUFFER_CAPACITY: usize = 0x4000;

const REG_SOUND1CNT_LO: u16 = 0x060;
const REG_SOUND1CNT_HI: u16 = 0x062;
const REG_SOUND1CNT_X: u16 = 0x064;
const REG_SOUND2CNT_LO: u16 = 0x068;
const REG_SOUND2CNT_HI: u16 = 0x06C;
const REG_SOUND3CNT_LO: u16 = 0x070;
const REG_SOUND3CNT_HI: u16 = 0x072;
const REG_SOUND3CNT_X: u16 = 0x074;
const REG_SOUND4CNT_LO: u16 = 0x078;
const REG_SOUND4CNT_HI: u16 = 0x07C;
const REG_SOUNDCNT_LO: u16 = 0x080;
const REG_SOUNDCNT_HI: u16 = 0x082;
const REG_SOUNDCNT_X: u16 = 0x084;
const REG_SOUNDBIAS: u16 = 0x088;
const REG_FIFO_A_LO: u32 = 0x0A0;
const REG_FIFO_B_LO: u32 = 0x0A4;

/// Mirror of `struct OracleAudioState` in `tests/support/oracle.c`.
#[repr(C)]
#[derive(Debug, PartialEq)]
struct OracleAudioState {
    ch1_sweep_shift: i32,
    ch1_sweep_time: i32,
    ch1_sweep_step: i32,
    ch1_sweep_direction: i32,
    ch1_sweep_enable: i32,
    ch1_sweep_occurred: i32,
    ch1_sweep_real_frequency: i32,
    ch1_env_length: i32,
    ch1_env_duty: i32,
    ch1_env_step_time: i32,
    ch1_env_initial_volume: i32,
    ch1_env_current_volume: i32,
    ch1_env_direction: i32,
    ch1_env_dead: i32,
    ch1_env_next_step: i32,
    ch1_frequency: i32,
    ch1_length: i32,
    ch1_stop: i32,
    ch1_last_update: i32,
    ch1_index: i32,
    ch1_sample: i32,
    ch2_sweep_shift: i32,
    ch2_sweep_time: i32,
    ch2_sweep_step: i32,
    ch2_sweep_direction: i32,
    ch2_sweep_enable: i32,
    ch2_sweep_occurred: i32,
    ch2_sweep_real_frequency: i32,
    ch2_env_length: i32,
    ch2_env_duty: i32,
    ch2_env_step_time: i32,
    ch2_env_initial_volume: i32,
    ch2_env_current_volume: i32,
    ch2_env_direction: i32,
    ch2_env_dead: i32,
    ch2_env_next_step: i32,
    ch2_frequency: i32,
    ch2_length: i32,
    ch2_stop: i32,
    ch2_last_update: i32,
    ch2_index: i32,
    ch2_sample: i32,
    ch3_size: i32,
    ch3_bank: i32,
    ch3_enable: i32,
    ch3_sample: i32,
    ch3_volume: i32,
    ch3_rate: i32,
    ch3_stop: i32,
    ch3_window: i32,
    ch3_readable: i32,
    ch3_next_update: i32,
    ch3_length: u32,
    ch3_wavedata: [u32; 8],
    ch4_env_length: i32,
    ch4_env_duty: i32,
    ch4_env_step_time: i32,
    ch4_env_initial_volume: i32,
    ch4_env_current_volume: i32,
    ch4_env_direction: i32,
    ch4_env_dead: i32,
    ch4_env_next_step: i32,
    ch4_ratio: i32,
    ch4_frequency: i32,
    ch4_power: i32,
    ch4_stop: i32,
    ch4_length: i32,
    ch4_n_samples: i32,
    ch4_samples: i32,
    ch4_sample: i32,
    ch4_lfsr: u32,
    ch4_last_event: u32,
    frame: i32,
    skip_frame: i32,
    psg_sample_interval: i32,
    psg_enable: i32,
    playing: [i32; 4],
    volume_right: i32,
    volume_left: i32,
    ch_right: [i32; 4],
    ch_left: [i32; 4],
    psg_last_sample: i32,
    psg_sample_index: i32,
    psg_cap_left: i32,
    psg_cap_right: i32,
    psg_current_samples: [i16; 64],
    volume: i32,
    volume_ch_a: i32,
    volume_ch_b: i32,
    ch_a_right: i32,
    ch_a_left: i32,
    ch_a_timer: i32,
    ch_b_right: i32,
    ch_b_left: i32,
    ch_b_timer: i32,
    enable: i32,
    samples: i32,
    soundbias: i32,
    sample_interval: i32,
    last_sample: i32,
    sample_index: u32,
    current_samples: [i16; 32],
    force_disable_ch_a: i32,
    force_disable_ch_b: i32,
    master_volume: i32,
    fifo: [[u32; 8]; 2],
    fifo_write: [i32; 2],
    fifo_read: [i32; 2],
    internal_sample: [u32; 2],
    internal_remaining: [i32; 2],
    dma_source: [i32; 2],
    fifo_samples: [[i8; 16]; 2],
    frame_when: u32,
    sample_when: u32,
    frame_priority: i32,
    sample_priority: i32,
    frame_scheduled: i32,
    sample_scheduled: i32,
    time: i32,
    io: [u16; 512],
    dma_reg: [u16; 4],
    dma_dest: [u32; 4],
    dma_when: [u32; 4],
    dma_next_count: [i32; 4],
    dma_source_offset: [i32; 4],
    dma_dest_offset: [i32; 4],
    dma_recalc_count: u32,
    dma_update_count: u32,
    rate_count: u32,
    rates: [u32; ORACLE_MAX_RATES],
    frame_call_count: u32,
    frame_calls: [i16; ORACLE_MAX_FRAME_CALLS * 2],
    buffer_call_count: u32,
    buffer_available: [u32; ORACLE_MAX_BUFFER_CALLS],
    produce_count: u32,
    interrupt_count: u32,
    buffer_available_now: u32,
    stream_flags: u32,
    stream_present: u32,
}

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_reset(handle: *mut c_void);
    fn oracle_timing_clear(handle: *mut c_void);
    fn oracle_set_stream(
        handle: *mut c_void,
        present: c_int,
        rate: c_int,
        frame: c_int,
        buffer: c_int,
    );
    fn oracle_advance(handle: *mut c_void, cycles: i32);
    fn oracle_write_reg(handle: *mut c_void, address: u16, value: u16);
    fn oracle_write_wave(handle: *mut c_void, address: c_int, value: u32);
    fn oracle_read_wave(handle: *mut c_void, address: c_int) -> u32;
    fn oracle_write_fifo(handle: *mut c_void, address: u16, value: u32) -> u32;
    fn oracle_sample_fifo(handle: *mut c_void, fifo_id: c_int, cycles: i32);
    fn oracle_sample(handle: *mut c_void, timestamp: i32);
    fn oracle_write_io(handle: *mut c_void, address: u16, value: u16);
    fn oracle_set_force_disable(handle: *mut c_void, a: c_int, b: c_int);
    fn oracle_dma_config(
        handle: *mut c_void,
        channel: c_int,
        reg: u16,
        dest: u32,
        source_offset: i32,
        dest_offset: i32,
        when: u32,
        next_count: i32,
    );
    fn oracle_dump_buffer(handle: *mut c_void, out: *mut i16, max_frames: usize) -> usize;
    fn oracle_get_state(handle: *mut c_void, out: *mut OracleAudioState);
}

#[derive(Clone, Copy, Debug)]
struct EventRecord {
    when: u32,
    priority: u32,
    scheduled: bool,
    seq: u64,
}

impl EventRecord {
    fn new(priority: u32) -> Self {
        Self {
            when: 0,
            priority,
            scheduled: false,
            seq: 0,
        }
    }
}

#[derive(Debug)]
struct Host {
    io: [u16; 512],
    master: u32,
    relative: i32,
    events: [EventRecord; 2],
    seq: u64,
    dma: [DmaFifo; 4],
    audio: VecDeque<StereoSample>,
    rates: Vec<u32>,
    frames: Vec<(i16, i16)>,
    buffer_calls: Vec<u32>,
    produce: u32,
    interrupts: u32,
    dma_recalc: u32,
    dma_update: u32,
    stream_present: bool,
    rate_enabled: bool,
    frame_enabled: bool,
    buffer_enabled: bool,
}

impl Host {
    fn new() -> Self {
        Self {
            io: [0; 512],
            master: 0,
            relative: 0,
            events: [EventRecord::new(0x10), EventRecord::new(0x18)],
            seq: 0,
            dma: [DmaFifo::default(); 4],
            audio: VecDeque::new(),
            rates: Vec::new(),
            frames: Vec::new(),
            buffer_calls: Vec::new(),
            produce: 0,
            interrupts: 0,
            dma_recalc: 0,
            dma_update: 0,
            stream_present: true,
            rate_enabled: true,
            frame_enabled: true,
            buffer_enabled: true,
        }
    }

    fn index(event: AudioEvent) -> usize {
        match event {
            AudioEvent::Frame => 0,
            AudioEvent::Sample => 1,
        }
    }

    fn event(&self, event: AudioEvent) -> &EventRecord {
        &self.events[Self::index(event)]
    }

    fn due_index(&self) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (index, event) in self.events.iter().enumerate() {
            if !event.scheduled {
                continue;
            }
            let when = event.when;
            if (when.wrapping_sub(self.master) as i32) > 0 {
                continue;
            }
            match best {
                None => best = Some(index),
                Some(other) => {
                    let other_event = &self.events[other];
                    let order = when
                        .cmp(&other_event.when)
                        .then(event.priority.cmp(&other_event.priority))
                        .then(event.seq.cmp(&other_event.seq));
                    if order.is_lt() {
                        best = Some(index);
                    }
                }
            }
        }
        best
    }

    fn next_event(&self) -> i32 {
        let mut best: Option<&EventRecord> = None;
        for event in &self.events {
            if !event.scheduled {
                continue;
            }
            let better = match best {
                None => true,
                Some(other) => event
                    .when
                    .cmp(&other.when)
                    .then(event.priority.cmp(&other.priority))
                    .then(event.seq.cmp(&other.seq))
                    .is_lt(),
            };
            if better {
                best = Some(event);
            }
        }
        match best {
            Some(event) => event.when.wrapping_sub(self.master) as i32,
            None => i32::MAX,
        }
    }

    fn tick(&mut self, audio: &mut Audio, cycles: i32) {
        self.master = self.master.wrapping_add(cycles as u32);
        while let Some(index) = self.due_index() {
            let when = self.events[index].when;
            let late = self.master.wrapping_sub(when);
            self.events[index].scheduled = false;
            let event = if index == 0 {
                AudioEvent::Frame
            } else {
                AudioEvent::Sample
            };
            audio.on_event(self, event, late);
        }
    }

    fn advance(&mut self, audio: &mut Audio, cycles: i32) {
        let target = (self.master as i32).wrapping_add(cycles);
        loop {
            let now = self.master as i32;
            if now >= target {
                break;
            }
            let remaining = target.wrapping_sub(now);
            let due = self.due_index().is_some();
            let next = self.next_event();
            let step = if due {
                0
            } else if next == i32::MAX || next > remaining {
                remaining
            } else {
                next
            };
            self.tick(audio, step);
        }
    }
}

impl AudioHost for Host {
    fn current_time(&self) -> i32 {
        self.master.wrapping_add(self.relative as u32) as i32
    }

    fn schedule(&mut self, event: AudioEvent, cycles: i32) {
        let when = self
            .master
            .wrapping_add(self.relative as u32)
            .wrapping_add(cycles as u32);
        let record = &mut self.events[Self::index(event)];
        record.when = when;
        record.scheduled = true;
        record.seq = self.seq;
        self.seq += 1;
    }

    fn deschedule(&mut self, event: AudioEvent) {
        self.events[Self::index(event)].scheduled = false;
    }

    fn until(&self, event: AudioEvent) -> i32 {
        self.event(event)
            .when
            .wrapping_sub(self.master)
            .wrapping_sub(self.relative as u32) as i32
    }

    fn read_io16(&self, index: usize) -> u16 {
        self.io[index]
    }

    fn write_io16(&mut self, index: usize, value: u16) {
        self.io[index] = value;
    }

    fn dma_fifo(&self, channel: i32) -> Option<DmaFifo> {
        usize::try_from(channel)
            .ok()
            .and_then(|index| self.dma.get(index))
            .copied()
    }

    fn set_dma_fifo(&mut self, channel: i32, dma: DmaFifo) {
        if let Ok(index) = usize::try_from(channel)
            && let Some(slot) = self.dma.get_mut(index)
        {
            *slot = dma;
        }
    }

    fn recalculate_dma_cycles(&mut self) {
        self.dma_recalc += 1;
    }

    fn dma_update(&mut self) {
        self.dma_update += 1;
    }

    fn clear_audio_buffer(&mut self) {
        self.audio.clear();
    }

    fn push_audio(&mut self, samples: &[StereoSample]) {
        for sample in samples {
            self.audio.push_back(*sample);
        }
        while self.audio.len() > AUDIO_BUFFER_CAPACITY {
            self.audio.pop_front();
        }
    }

    fn audio_buffer_available(&self) -> usize {
        self.audio.len()
    }

    fn post_audio_frame(&mut self, left: i16, right: i16) {
        if self.stream_present && self.frame_enabled {
            self.frames.push((left, right));
        }
    }

    fn post_audio_buffer(&mut self, available: usize) {
        if self.stream_present && self.buffer_enabled {
            self.buffer_calls.push(available as u32);
        }
    }

    fn audio_rate_changed(&mut self, rate: u32) {
        if self.stream_present && self.rate_enabled {
            self.rates.push(rate);
        }
    }

    fn produce_audio(&mut self) -> bool {
        self.produce += 1;
        true
    }

    fn interrupt(&mut self) {
        self.interrupts += 1;
    }
}

struct Fx {
    host: Host,
    audio: Audio,
    oracle: *mut c_void,
}

impl Fx {
    fn new() -> Self {
        let host = Host::new();
        let mut audio = Audio::new(GBA_AUDIO_SAMPLES);
        let mut host = host;
        let oracle = unsafe { oracle_new() };
        audio.reset(&mut host);
        Self {
            host,
            audio,
            oracle,
        }
    }

    fn with_stream(present: bool, rate: bool, frame: bool, buffer: bool) -> Self {
        let mut fx = Self::new();
        fx.set_stream(present, rate, frame, buffer);
        fx
    }

    fn set_stream(&mut self, present: bool, rate: bool, frame: bool, buffer: bool) {
        self.host.stream_present = present;
        self.host.rate_enabled = rate;
        self.host.frame_enabled = frame;
        self.host.buffer_enabled = buffer;
        unsafe {
            oracle_set_stream(
                self.oracle,
                i32::from(present),
                i32::from(rate),
                i32::from(frame),
                i32::from(buffer),
            );
        }
    }

    fn advance(&mut self, cycles: i32) {
        self.host.advance(&mut self.audio, cycles);
        unsafe { oracle_advance(self.oracle, cycles) };
    }

    fn write_reg(&mut self, address: u16, value: u16) {
        unsafe { oracle_write_reg(self.oracle, address, value) };
        match address {
            REG_SOUND1CNT_LO => self.audio.write_sound1cnt_lo(&mut self.host, value),
            REG_SOUND1CNT_HI => self.audio.write_sound1cnt_hi(&mut self.host, value),
            REG_SOUND1CNT_X => self.audio.write_sound1cnt_x(&mut self.host, value),
            REG_SOUND2CNT_LO => self.audio.write_sound2cnt_lo(&mut self.host, value),
            REG_SOUND2CNT_HI => self.audio.write_sound2cnt_hi(&mut self.host, value),
            REG_SOUND3CNT_LO => self.audio.write_sound3cnt_lo(&mut self.host, value),
            REG_SOUND3CNT_HI => self.audio.write_sound3cnt_hi(&mut self.host, value),
            REG_SOUND3CNT_X => self.audio.write_sound3cnt_x(&mut self.host, value),
            REG_SOUND4CNT_LO => self.audio.write_sound4cnt_lo(&mut self.host, value),
            REG_SOUND4CNT_HI => self.audio.write_sound4cnt_hi(&mut self.host, value),
            REG_SOUNDCNT_LO => self.audio.write_soundcnt_lo(&mut self.host, value),
            REG_SOUNDCNT_HI => self.audio.write_soundcnt_hi(value),
            REG_SOUNDCNT_X => self.audio.write_soundcnt_x(&mut self.host, value),
            REG_SOUNDBIAS => self.audio.write_soundbias(&mut self.host, value),
            _ => {}
        }
    }

    fn write_wave(&mut self, address: usize, value: u32) {
        unsafe { oracle_write_wave(self.oracle, address as c_int, value) };
        self.audio.write_wave_ram(&mut self.host, address, value);
    }

    fn read_wave(&mut self, address: usize) -> u32 {
        let expected = unsafe { oracle_read_wave(self.oracle, address as c_int) };
        let actual = self.audio.read_wave_ram(&mut self.host, address);
        assert_eq!(actual, expected, "wave RAM read at {address}");
        actual
    }

    fn write_fifo(&mut self, address: u32, value: u32) -> u32 {
        let expected = unsafe { oracle_write_fifo(self.oracle, address as u16, value) };
        let actual = self.audio.write_fifo(address, value);
        assert_eq!(actual, expected, "FIFO write return at {address:#x}");
        actual
    }

    fn sample_fifo(&mut self, fifo_id: i32, cycles: i32) {
        unsafe { oracle_sample_fifo(self.oracle, fifo_id, cycles) };
        self.audio.sample_fifo(&mut self.host, fifo_id, cycles);
    }

    fn sample(&mut self, timestamp: i32) {
        unsafe { oracle_sample(self.oracle, timestamp) };
        self.audio.sample(timestamp);
    }

    fn write_io(&mut self, address: u16, value: u16) {
        unsafe { oracle_write_io(self.oracle, address, value) };
        self.host.write_io16((address >> 1) as usize, value);
    }

    fn dma_config(&mut self, channel: usize, dma: DmaFifo) {
        unsafe {
            oracle_dma_config(
                self.oracle,
                channel as c_int,
                dma.reg,
                dma.dest,
                dma.source_offset,
                dma.dest_offset,
                dma.when,
                dma.next_count,
            )
        };
        self.host.dma[channel] = dma;
    }

    fn set_force_disable(&mut self, a: bool, b: bool) {
        unsafe { oracle_set_force_disable(self.oracle, i32::from(a), i32::from(b)) };
        self.audio.force_disable_ch_a = a;
        self.audio.force_disable_ch_b = b;
    }

    fn reset(&mut self) {
        unsafe { oracle_reset(self.oracle) };
        self.audio.reset(&mut self.host);
    }

    fn timing_clear(&mut self) {
        unsafe { oracle_timing_clear(self.oracle) };
        self.host.master = 0;
        self.host.relative = 0;
        self.host.events[0].scheduled = false;
        self.host.events[1].scheduled = false;
    }

    fn oracle_state(&self) -> Box<OracleAudioState> {
        let mut state = Box::<OracleAudioState>::new_uninit();
        unsafe {
            oracle_get_state(self.oracle, state.as_mut_ptr());
            state.assume_init()
        }
    }

    fn oracle_buffer(&self) -> Vec<i16> {
        let mut buffer = vec![0i16; AUDIO_BUFFER_CAPACITY * 2];
        let frames =
            unsafe { oracle_dump_buffer(self.oracle, buffer.as_mut_ptr(), AUDIO_BUFFER_CAPACITY) };
        buffer.truncate(frames * 2);
        buffer
    }

    fn check(&self) {
        let state = self.oracle_state();
        let psg = &self.audio.psg;
        let host = &self.host;

        macro_rules! same {
            ($name:literal, $left:expr, $right:expr) => {
                assert_eq!($left, $right, "{}", $name);
            };
        }
        macro_rules! same_bool {
            ($name:literal, $left:expr, $right:expr) => {
                assert_eq!(i32::from($left), $right, "{}", $name);
            };
        }

        same!(
            "ch1 sweep shift",
            psg.ch1.sweep.shift,
            state.ch1_sweep_shift
        );
        same!("ch1 sweep time", psg.ch1.sweep.time, state.ch1_sweep_time);
        same!("ch1 sweep step", psg.ch1.sweep.step, state.ch1_sweep_step);
        same_bool!(
            "ch1 sweep direction",
            psg.ch1.sweep.direction,
            state.ch1_sweep_direction
        );
        same_bool!(
            "ch1 sweep enable",
            psg.ch1.sweep.enable,
            state.ch1_sweep_enable
        );
        same_bool!(
            "ch1 sweep occurred",
            psg.ch1.sweep.occurred,
            state.ch1_sweep_occurred
        );
        same!(
            "ch1 sweep real frequency",
            psg.ch1.sweep.real_frequency,
            state.ch1_sweep_real_frequency
        );
        same!(
            "ch1 env length",
            psg.ch1.envelope.length,
            state.ch1_env_length
        );
        same!("ch1 env duty", psg.ch1.envelope.duty, state.ch1_env_duty);
        same!(
            "ch1 env step time",
            psg.ch1.envelope.step_time,
            state.ch1_env_step_time
        );
        same!(
            "ch1 env initial volume",
            psg.ch1.envelope.initial_volume,
            state.ch1_env_initial_volume
        );
        same!(
            "ch1 env current volume",
            psg.ch1.envelope.current_volume,
            state.ch1_env_current_volume
        );
        same_bool!(
            "ch1 env direction",
            psg.ch1.envelope.direction,
            state.ch1_env_direction
        );
        same!("ch1 env dead", psg.ch1.envelope.dead, state.ch1_env_dead);
        same!(
            "ch1 env next step",
            psg.ch1.envelope.next_step,
            state.ch1_env_next_step
        );
        same!(
            "ch1 frequency",
            psg.ch1.control.frequency,
            state.ch1_frequency
        );
        same!("ch1 length", psg.ch1.control.length, state.ch1_length);
        same_bool!("ch1 stop", psg.ch1.control.stop, state.ch1_stop);
        same!(
            "ch1 last update",
            psg.ch1.last_update,
            state.ch1_last_update
        );
        same!("ch1 index", i32::from(psg.ch1.index), state.ch1_index);
        same!("ch1 sample", i32::from(psg.ch1.sample), state.ch1_sample);

        same!(
            "ch2 sweep shift",
            psg.ch2.sweep.shift,
            state.ch2_sweep_shift
        );
        same!("ch2 sweep time", psg.ch2.sweep.time, state.ch2_sweep_time);
        same!("ch2 sweep step", psg.ch2.sweep.step, state.ch2_sweep_step);
        same_bool!(
            "ch2 sweep direction",
            psg.ch2.sweep.direction,
            state.ch2_sweep_direction
        );
        same_bool!(
            "ch2 sweep enable",
            psg.ch2.sweep.enable,
            state.ch2_sweep_enable
        );
        same_bool!(
            "ch2 sweep occurred",
            psg.ch2.sweep.occurred,
            state.ch2_sweep_occurred
        );
        same!(
            "ch2 sweep real frequency",
            psg.ch2.sweep.real_frequency,
            state.ch2_sweep_real_frequency
        );
        same!(
            "ch2 env length",
            psg.ch2.envelope.length,
            state.ch2_env_length
        );
        same!("ch2 env duty", psg.ch2.envelope.duty, state.ch2_env_duty);
        same!(
            "ch2 env step time",
            psg.ch2.envelope.step_time,
            state.ch2_env_step_time
        );
        same!(
            "ch2 env initial volume",
            psg.ch2.envelope.initial_volume,
            state.ch2_env_initial_volume
        );
        same!(
            "ch2 env current volume",
            psg.ch2.envelope.current_volume,
            state.ch2_env_current_volume
        );
        same_bool!(
            "ch2 env direction",
            psg.ch2.envelope.direction,
            state.ch2_env_direction
        );
        same!("ch2 env dead", psg.ch2.envelope.dead, state.ch2_env_dead);
        same!(
            "ch2 env next step",
            psg.ch2.envelope.next_step,
            state.ch2_env_next_step
        );
        same!(
            "ch2 frequency",
            psg.ch2.control.frequency,
            state.ch2_frequency
        );
        same!("ch2 length", psg.ch2.control.length, state.ch2_length);
        same_bool!("ch2 stop", psg.ch2.control.stop, state.ch2_stop);
        same!(
            "ch2 last update",
            psg.ch2.last_update,
            state.ch2_last_update
        );
        same!("ch2 index", i32::from(psg.ch2.index), state.ch2_index);
        same!("ch2 sample", i32::from(psg.ch2.sample), state.ch2_sample);

        same_bool!("ch3 size", psg.ch3.size, state.ch3_size);
        same_bool!("ch3 bank", psg.ch3.bank, state.ch3_bank);
        same_bool!("ch3 enable", psg.ch3.enable, state.ch3_enable);
        same!("ch3 sample", i32::from(psg.ch3.sample), state.ch3_sample);
        same!("ch3 length", psg.ch3.length, state.ch3_length);
        same!("ch3 volume", psg.ch3.volume, state.ch3_volume);
        same!("ch3 rate", psg.ch3.rate, state.ch3_rate);
        same_bool!("ch3 stop", psg.ch3.stop, state.ch3_stop);
        same!("ch3 window", psg.ch3.window, state.ch3_window);
        same_bool!("ch3 readable", psg.ch3.readable, state.ch3_readable);
        same!(
            "ch3 next update",
            psg.ch3.next_update,
            state.ch3_next_update
        );
        same!("ch3 wavedata", psg.ch3.wavedata32, state.ch3_wavedata);

        same!(
            "ch4 env length",
            psg.ch4.envelope.length,
            state.ch4_env_length
        );
        same!("ch4 env duty", psg.ch4.envelope.duty, state.ch4_env_duty);
        same!(
            "ch4 env step time",
            psg.ch4.envelope.step_time,
            state.ch4_env_step_time
        );
        same!(
            "ch4 env initial volume",
            psg.ch4.envelope.initial_volume,
            state.ch4_env_initial_volume
        );
        same!(
            "ch4 env current volume",
            psg.ch4.envelope.current_volume,
            state.ch4_env_current_volume
        );
        same_bool!(
            "ch4 env direction",
            psg.ch4.envelope.direction,
            state.ch4_env_direction
        );
        same!("ch4 env dead", psg.ch4.envelope.dead, state.ch4_env_dead);
        same!(
            "ch4 env next step",
            psg.ch4.envelope.next_step,
            state.ch4_env_next_step
        );
        same!("ch4 ratio", psg.ch4.ratio, state.ch4_ratio);
        same!("ch4 frequency", psg.ch4.frequency, state.ch4_frequency);
        same_bool!("ch4 power", psg.ch4.power, state.ch4_power);
        same_bool!("ch4 stop", psg.ch4.stop, state.ch4_stop);
        same!("ch4 length", psg.ch4.length, state.ch4_length);
        same!("ch4 n samples", psg.ch4.n_samples, state.ch4_n_samples);
        same!("ch4 samples", psg.ch4.samples, state.ch4_samples);
        same!("ch4 sample", i32::from(psg.ch4.sample), state.ch4_sample);
        same!("ch4 lfsr", psg.ch4.lfsr, state.ch4_lfsr);
        same!("ch4 last event", psg.ch4.last_event, state.ch4_last_event);

        same!("frame", psg.frame, state.frame);
        same_bool!("skip frame", psg.skip_frame, state.skip_frame);
        same!(
            "psg sample interval",
            psg.sample_interval,
            state.psg_sample_interval
        );
        same_bool!("psg enable", psg.enable, state.psg_enable);
        same!(
            "playing",
            [
                i32::from(psg.playing_ch1),
                i32::from(psg.playing_ch2),
                i32::from(psg.playing_ch3),
                i32::from(psg.playing_ch4),
            ],
            state.playing
        );
        same!(
            "psg volume right",
            i32::from(psg.volume_right),
            state.volume_right
        );
        same!(
            "psg volume left",
            i32::from(psg.volume_left),
            state.volume_left
        );
        same!(
            "psg ch right",
            [
                i32::from(psg.ch1_right),
                i32::from(psg.ch2_right),
                i32::from(psg.ch3_right),
                i32::from(psg.ch4_right),
            ],
            state.ch_right
        );
        same!(
            "psg ch left",
            [
                i32::from(psg.ch1_left),
                i32::from(psg.ch2_left),
                i32::from(psg.ch3_left),
                i32::from(psg.ch4_left),
            ],
            state.ch_left
        );
        same!("psg last sample", psg.last_sample, state.psg_last_sample);
        same!("psg sample index", psg.sample_index, state.psg_sample_index);
        same!("psg cap left", psg.cap_left, state.psg_cap_left);
        same!("psg cap right", psg.cap_right, state.psg_cap_right);
        for (index, sample) in psg.current_samples.iter().enumerate() {
            same!(
                "psg current sample left",
                sample.left,
                state.psg_current_samples[index * 2]
            );
            same!(
                "psg current sample right",
                sample.right,
                state.psg_current_samples[index * 2 + 1]
            );
        }

        same!("volume", i32::from(self.audio.volume), state.volume);
        same_bool!("volume ch a", self.audio.volume_ch_a, state.volume_ch_a);
        same_bool!("volume ch b", self.audio.volume_ch_b, state.volume_ch_b);
        same_bool!("ch a right", self.audio.ch_a_right, state.ch_a_right);
        same_bool!("ch a left", self.audio.ch_a_left, state.ch_a_left);
        same_bool!("ch a timer", self.audio.ch_a_timer, state.ch_a_timer);
        same_bool!("ch b right", self.audio.ch_b_right, state.ch_b_right);
        same_bool!("ch b left", self.audio.ch_b_left, state.ch_b_left);
        same_bool!("ch b timer", self.audio.ch_b_timer, state.ch_b_timer);
        same_bool!("wrapper enable", self.audio.enable, state.enable);
        same!("samples", self.audio.samples as i32, state.samples);
        same!(
            "soundbias",
            i32::from(self.audio.soundbias),
            state.soundbias
        );
        same!(
            "sample interval",
            self.audio.sample_interval,
            state.sample_interval
        );
        same!("last sample", self.audio.last_sample, state.last_sample);
        same!("sample index", self.audio.sample_index, state.sample_index);
        for (index, sample) in self.audio.current_samples.iter().enumerate() {
            same!(
                "current sample left",
                sample.left,
                state.current_samples[index * 2]
            );
            same!(
                "current sample right",
                sample.right,
                state.current_samples[index * 2 + 1]
            );
        }
        same_bool!(
            "force disable ch a",
            self.audio.force_disable_ch_a,
            state.force_disable_ch_a
        );
        same_bool!(
            "force disable ch b",
            self.audio.force_disable_ch_b,
            state.force_disable_ch_b
        );
        same!(
            "master volume",
            self.audio.master_volume,
            state.master_volume
        );

        same!("fifo A data", self.audio.ch_a.fifo, state.fifo[0]);
        same!("fifo B data", self.audio.ch_b.fifo, state.fifo[1]);
        same!(
            "fifo write",
            [self.audio.ch_a.fifo_write, self.audio.ch_b.fifo_write],
            state.fifo_write
        );
        same!(
            "fifo read",
            [self.audio.ch_a.fifo_read, self.audio.ch_b.fifo_read],
            state.fifo_read
        );
        same!(
            "internal sample",
            [
                self.audio.ch_a.internal_sample,
                self.audio.ch_b.internal_sample
            ],
            state.internal_sample
        );
        same!(
            "internal remaining",
            [
                self.audio.ch_a.internal_remaining,
                self.audio.ch_b.internal_remaining
            ],
            state.internal_remaining
        );
        same!(
            "fifo dma source",
            [self.audio.ch_a.dma_source, self.audio.ch_b.dma_source],
            state.dma_source
        );
        same!(
            "fifo samples A",
            self.audio.ch_a.samples,
            state.fifo_samples[0]
        );
        same!(
            "fifo samples B",
            self.audio.ch_b.samples,
            state.fifo_samples[1]
        );

        let frame_event = host.event(AudioEvent::Frame);
        let sample_event = host.event(AudioEvent::Sample);
        same!("frame when", frame_event.when, state.frame_when);
        same!("sample when", sample_event.when, state.sample_when);
        same!(
            "frame priority",
            frame_event.priority as i32,
            state.frame_priority
        );
        same!(
            "sample priority",
            sample_event.priority as i32,
            state.sample_priority
        );
        same!(
            "frame scheduled",
            i32::from(frame_event.scheduled),
            state.frame_scheduled
        );
        same!(
            "sample scheduled",
            i32::from(sample_event.scheduled),
            state.sample_scheduled
        );
        same!("time", host.current_time(), state.time);
        same!("io", host.io, state.io);

        for channel in 0..4 {
            same!("dma reg", host.dma[channel].reg, state.dma_reg[channel]);
            same!("dma dest", host.dma[channel].dest, state.dma_dest[channel]);
            same!("dma when", host.dma[channel].when, state.dma_when[channel]);
            same!(
                "dma next count",
                host.dma[channel].next_count,
                state.dma_next_count[channel]
            );
            same!(
                "dma source offset",
                host.dma[channel].source_offset,
                state.dma_source_offset[channel]
            );
            same!(
                "dma dest offset",
                host.dma[channel].dest_offset,
                state.dma_dest_offset[channel]
            );
        }
        same!("dma recalc count", host.dma_recalc, state.dma_recalc_count);
        same!("dma update count", host.dma_update, state.dma_update_count);

        same!("rate count", host.rates.len() as u32, state.rate_count);
        same!("rates", &host.rates[..], &state.rates[..host.rates.len()]);
        same!(
            "frame call count",
            host.frames.len() as u32,
            state.frame_call_count
        );
        let mut flat = Vec::with_capacity(host.frames.len() * 2);
        for (left, right) in &host.frames {
            flat.push(*left);
            flat.push(*right);
        }
        same!("frame calls", &flat[..], &state.frame_calls[..flat.len()]);
        same!(
            "buffer call count",
            host.buffer_calls.len() as u32,
            state.buffer_call_count
        );
        same!(
            "buffer calls",
            &host.buffer_calls[..],
            &state.buffer_available[..host.buffer_calls.len()]
        );
        same!("produce count", host.produce, state.produce_count);
        same!("interrupt count", host.interrupts, state.interrupt_count);
        same!(
            "buffer available now",
            u32::try_from(host.audio.len()).unwrap(),
            state.buffer_available_now
        );
        same!(
            "stream present",
            u32::from(host.stream_present),
            state.stream_present
        );
        let flags = u32::from(host.rate_enabled) * 0x2
            + u32::from(host.frame_enabled) * 0x4
            + u32::from(host.buffer_enabled) * 0x8;
        same!("stream flags", flags, state.stream_flags);

        let mut rust_buffer = Vec::with_capacity(host.audio.len() * 2);
        for sample in &host.audio {
            rust_buffer.push(sample.left);
            rust_buffer.push(sample.right);
        }
        same!("audio buffer", rust_buffer, self.oracle_buffer());
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        unsafe { oracle_free(self.oracle) };
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 32) as u32
    }

    fn range(&mut self, limit: u32) -> u32 {
        if limit == 0 { 0 } else { self.next() % limit }
    }
}

#[test]
fn reset_state_matches() {
    let fx = Fx::new();
    fx.check();
    let state = fx.oracle_state();
    assert_eq!(state.samples, GBA_AUDIO_SAMPLES as i32);
    assert_eq!(state.fifo_write, [0, 0]);
    assert_eq!(state.fifo_read, [0, 0]);
    assert_eq!(state.dma_source, [1, 2]);
    assert_eq!(state.soundbias, 0x200);
    assert_eq!(state.sample_interval, 512);
    assert_eq!(state.master_volume, 0x100);
    assert_eq!(state.frame_scheduled, 1);
    assert_eq!(state.sample_scheduled, 1);
    assert_eq!(state.frame_priority, 0x10);
    assert_eq!(state.sample_priority, 0x18);
}

#[test]
fn random_psg_register_sequences() {
    let mut fx = Fx::new();
    let mut rng = Rng(0x1234_5678_9ABC_DEF0);
    let registers = [
        REG_SOUND1CNT_LO,
        REG_SOUND1CNT_HI,
        REG_SOUND1CNT_X,
        REG_SOUND2CNT_LO,
        REG_SOUND2CNT_HI,
        REG_SOUND3CNT_LO,
        REG_SOUND3CNT_HI,
        REG_SOUND3CNT_X,
        REG_SOUND4CNT_LO,
        REG_SOUND4CNT_HI,
        REG_SOUNDCNT_LO,
        REG_SOUNDCNT_HI,
        REG_SOUNDCNT_X,
        REG_SOUNDBIAS,
    ];

    for step in 0..600 {
        if step % 37 == 0 {
            fx.write_reg(REG_SOUNDCNT_X, 0x0080);
        }
        if step % 53 == 0 {
            fx.advance(i32::try_from(rng.range(4000)).unwrap());
        }
        let register = registers[rng.range(registers.len() as u32) as usize];
        let value = rng.next() as u16;
        fx.write_reg(register, value);
        if step % 97 == 0 {
            let timestamp = fx.host.current_time() + rng.range(3000) as i32;
            fx.sample(timestamp);
            fx.check();
        }
    }
    fx.advance(500_000);
    fx.check();
}

#[test]
fn trigger_and_retrigger() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_LO, 0x77FF);
    fx.write_reg(REG_SOUNDCNT_HI, 0x0304);

    for iteration in 0..80u16 {
        fx.advance(i32::from(iteration % 7) * 3000 + 100);
        fx.write_reg(REG_SOUND1CNT_LO, 0x0010 | (iteration & 0x7F));
        fx.write_reg(REG_SOUND1CNT_HI, 0x8000 | (iteration * 0x21));
        fx.write_reg(REG_SOUND1CNT_X, 0x8400 | (0x400 | (iteration & 0x7FF)));
        fx.write_reg(REG_SOUND2CNT_LO, 0x20 | (iteration & 0x3F));
        fx.write_reg(REG_SOUND2CNT_HI, 0x4000 | (iteration * 0x11));
        fx.write_reg(
            REG_SOUND2CNT_HI,
            0xC000 | (0x200 | ((iteration * 3) & 0x7FF)),
        );
        fx.write_reg(REG_SOUND3CNT_LO, 0x0080 | ((iteration & 3) << 5));
        fx.write_reg(REG_SOUND3CNT_HI, 0x2000 | (iteration & 0xFF));
        fx.write_reg(REG_SOUND3CNT_X, 0x8200 | (0x300 | (iteration & 0x7FF)));
        fx.write_reg(REG_SOUND4CNT_LO, 0x1F | (iteration & 0x3F));
        fx.write_reg(REG_SOUND4CNT_HI, 0x4000 | 0x20 | (iteration & 0xF));
        fx.write_reg(REG_SOUND4CNT_HI, 0xC000 | 0x08 | (iteration & 0xF));
        if iteration % 5 == 0 {
            fx.check();
        }
    }
    fx.advance(400_000);
    fx.check();
}

#[test]
fn envelope_and_sweep() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_LO, 0x77FF);
    fx.write_reg(REG_SOUNDCNT_HI, 0x0002);

    // Channel 1: increasing envelope and a slow upward sweep.
    fx.write_reg(REG_SOUND1CNT_LO, 0x0012);
    fx.write_reg(REG_SOUND1CNT_HI, 0x8100 | 0x00A0);
    fx.write_reg(REG_SOUND1CNT_X, 0x8400 | 0x0400);
    // Channel 2: decreasing envelope.
    fx.write_reg(REG_SOUND2CNT_LO, 0x4020);
    fx.write_reg(REG_SOUND2CNT_HI, 0x4000 | 0x00B0);
    fx.write_reg(REG_SOUND2CNT_HI, 0xC000 | 0x0300);

    for _ in 0..600 {
        fx.advance(10_000);
        fx.check();
    }
    let state = fx.oracle_state();
    assert!(state.frame_call_count > 0);
    assert!(
        fx.host
            .frames
            .iter()
            .any(|&(left, right)| left != 0 || right != 0),
        "the envelope test must actually emit non-silent audio"
    );

    // Retrigger both with different envelope parameters.
    fx.write_reg(REG_SOUND1CNT_LO, 0x000E);
    fx.write_reg(REG_SOUND1CNT_HI, 0x00F3);
    fx.write_reg(REG_SOUND1CNT_X, 0x8600 | 0x0700);
    fx.write_reg(REG_SOUND2CNT_LO, 0x8030);
    fx.write_reg(REG_SOUND2CNT_HI, 0x00E5);
    fx.write_reg(REG_SOUND2CNT_HI, 0xC400 | 0x0200);
    for _ in 0..50 {
        fx.advance(10_000);
        fx.check();
    }
}

#[test]
fn wave_ram_banks_and_rotation() {
    let mut fx = Fx::new();
    // Wave RAM writes while the hardware is off hit bank 1.
    for address in 0..4 {
        let value = 0xDEAD_BEEF ^ (address as u32 * 0x0101_0101);
        fx.write_wave(address, value);
    }
    for address in 0..4 {
        let mut value = 0x1020_3040 ^ (address as u32 * 0x0010_2030);
        fx.write_wave(address, value);
        value = fx.read_wave(address);
        assert_ne!(value, 0);
    }
    fx.check();

    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_LO, 0x77FF);
    fx.write_reg(REG_SOUNDCNT_HI, 0x0000);
    for address in 0..4 {
        fx.write_wave(address, 0x1122_3344 | ((address as u32) << 8));
    }
    // Select the bank holding the data for playback (bank bit set) and start the channel.
    fx.write_reg(REG_SOUND3CNT_LO, 0x0080 | 0x0040);
    fx.write_reg(REG_SOUND3CNT_HI, 0x6000 | 0x00FF);
    fx.write_reg(REG_SOUND3CNT_X, 0x8700 | 0x0500);
    fx.advance(50_000);
    fx.check();
    assert_ne!(fx.oracle_state().ch3_wavedata, [0; 8]);
    assert!(
        fx.host
            .frames
            .iter()
            .any(|&(left, right)| left != 0 || right != 0),
        "wave channel must emit audio"
    );

    // Switch bank size while playing (64-nibble mode rotates through both banks).
    fx.write_reg(REG_SOUND3CNT_LO, 0x0080 | 0x0020);
    fx.write_reg(REG_SOUND3CNT_X, 0x8700 | 0x0300);
    fx.advance(60_000);
    fx.check();
    fx.write_reg(REG_SOUND3CNT_LO, 0x0080 | 0x0020 | 0x0040);
    fx.advance(60_000);
    fx.check();
    for address in 0..4 {
        fx.write_wave(address, 0xA5A5_5A5A ^ (address as u32));
        fx.read_wave(address);
    }
    fx.advance(30_000);
    fx.check();
}

#[test]
fn noise_lfsr_15_and_7_bit() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    // NR50 = 0xFF (max terminal volume), NR51 = 0xFF (all four channels both sides).
    fx.write_reg(REG_SOUNDCNT_LO, 0xFFFF);
    fx.write_reg(REG_SOUNDCNT_HI, 0x0000);

    // Long 15-bit LFSR with a sustained envelope.
    fx.write_reg(REG_SOUND4CNT_LO, 0xF025);
    fx.write_reg(REG_SOUND4CNT_HI, 0x8000 | 0x0021);
    for _ in 0..30 {
        fx.advance(20_000);
        fx.check();
    }

    let state = fx.oracle_state();
    assert_ne!(state.ch4_lfsr, 0, "15-bit LFSR must have advanced");
    assert!(
        fx.host
            .frames
            .iter()
            .any(|&(left, right)| left != 0 || right != 0),
        "noise channel must emit non-silent audio"
    );

    // 7-bit (power) mode and fast clock.
    fx.write_reg(REG_SOUND4CNT_LO, 0xC010);
    fx.write_reg(REG_SOUND4CNT_HI, 0x4000 | 0x0007);
    fx.write_reg(REG_SOUND4CNT_HI, 0x8000 | 0x000F);
    for _ in 0..30 {
        fx.advance(20_000);
        fx.check();
    }

    // Batched path with a large time gap.
    fx.write_reg(REG_SOUND4CNT_LO, 0xF008);
    fx.write_reg(REG_SOUND4CNT_HI, 0xC000 | 0x00F5);
    fx.advance(900_000);
    fx.check();
    assert!(fx.oracle_state().ch4_n_samples > 0);
}

#[test]
fn fifo_fills_and_sampling() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_LO, 0x77FF);
    // Both FIFOs to the left and right, timer-driven, full volume, sound A 100%.
    fx.write_reg(REG_SOUNDCNT_HI, 0xBB02);

    for i in 0..20u32 {
        let value = 0x8080_8080u32.wrapping_add(i.wrapping_mul(0x0101_0101));
        fx.write_fifo(REG_FIFO_A_LO, value);
        let value_b = 0x4040_4040u32.wrapping_add(i.wrapping_mul(0x0001_0110));
        fx.write_fifo(REG_FIFO_B_LO, value_b);
        fx.advance(900);
        fx.sample_fifo(0, 3);
        fx.sample_fifo(1, 5);
        fx.check();
    }

    // Partial FIFO with timer-late sampling and both bias resolutions.
    for resolution in 0..4u16 {
        fx.write_reg(REG_SOUNDBIAS, resolution << 14 | 0x0201);
        fx.advance(1500);
        fx.sample_fifo(0, 7);
        fx.sample_fifo(1, 0);
        fx.check();
    }

    // Reset the FIFO read and write cursors through SOUNDCNT_HI.
    fx.write_reg(REG_SOUNDCNT_HI, 0xBB02 | 0x8800);
    fx.check();
    for i in 0..6u32 {
        fx.write_fifo(REG_FIFO_A_LO, 0x1234_5678 ^ i);
        fx.write_fifo(REG_FIFO_B_LO, 0x9ABC_DEF0 ^ i);
    }
    fx.sample_fifo(0, 11);
    fx.sample_fifo(1, 13);
    fx.advance(30_000);
    fx.check();
    assert!(
        fx.host
            .frames
            .iter()
            .any(|&(left, right)| left != 0 || right != 0),
        "FIFO audio must reach the output"
    );
}

#[test]
fn invalid_fifo_address_is_a_no_op() {
    let mut fx = Fx::new();
    // Unknown addresses return the written value and leave both FIFOs untouched.
    assert_eq!(fx.write_fifo(0x0A2, 0xDEADBEEF), 0xDEADBEEF);
    assert_eq!(fx.write_fifo(0x0A8, 0xCAFEF00D), 0xCAFEF00D);
    fx.check();
    assert_eq!(fx.oracle_state().fifo_write, [0, 0]);
    assert_eq!(fx.oracle_state().fifo_read, [0, 0]);
}

#[test]
fn fifo_dma_requests() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_HI, 0x0B02);

    // Configure DMA1 for FIFO A and DMA2 for FIFO B with custom timing.
    fx.dma_config(
        1,
        DmaFifo {
            reg: 0x8000 | (3 << 12) | (2 << 7) | (1 << 10),
            dest: 0x0400_00A0,
            source_offset: 2,
            dest_offset: 2,
            when: 0,
            next_count: 0,
        },
    );
    fx.dma_config(
        2,
        DmaFifo {
            reg: (3 << 12) | (1 << 7),
            dest: 0x0400_00A4,
            source_offset: -2,
            dest_offset: 3,
            when: 0,
            next_count: 0,
        },
    );
    fx.check();

    // Empty-ish FIFO triggers a request.
    fx.sample_fifo(0, 17);
    fx.sample_fifo(1, 19);
    fx.check();

    // Invalid destination must leave the descriptor otherwise untouched (and not crash).
    fx.dma_config(
        1,
        DmaFifo {
            reg: 0x8000 | (3 << 12) | (3 << 7),
            dest: 0x0400_00B0,
            source_offset: 8,
            dest_offset: 8,
            when: 0,
            next_count: 0,
        },
    );
    fx.sample_fifo(0, 2);
    fx.check();

    // Fill FIFO A completely, then drain it: no more requests until it is low again.
    for i in 0..8u32 {
        fx.write_fifo(REG_FIFO_A_LO, i | 0x0101_0101);
    }
    fx.sample_fifo(0, 1);
    fx.check();
    for _ in 0..4 {
        fx.sample_fifo(0, 1);
        fx.advance(1024);
        fx.check();
    }

    // Non-custom timing must not schedule anything.
    fx.dma_config(
        1,
        DmaFifo {
            reg: 0x8000 | (1 << 12) | (2 << 7),
            dest: 0x0400_00A0,
            source_offset: 0,
            dest_offset: 0,
            when: 1234,
            next_count: 9,
        },
    );
    fx.sample_fifo(0, 4);
    fx.check();
}

#[test]
fn soundbias_and_resolution() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_LO, 0x77FF);
    fx.write_reg(REG_SOUNDCNT_HI, 0x0300 | 0x0002);
    fx.write_reg(REG_SOUND1CNT_LO, 0x0014);
    fx.write_reg(REG_SOUND1CNT_HI, 0x8100 | 0x00A0);
    fx.write_reg(REG_SOUND1CNT_X, 0x8400 | 0x0400);

    for resolution in 0..4u16 {
        let bias = 0x0200 | (resolution << 14) | (resolution * 0x40);
        fx.write_reg(REG_SOUNDBIAS, bias);
        fx.advance(40_000);
        fx.check();
        fx.sample(fx.host.current_time() + 17);
        fx.check();
    }

    // Large bias values exercise the clamp in _applyBias.
    for bias in [0x0000u16, 0x03FF, 0x8000, 0xC3FE, 0x1234] {
        fx.write_reg(REG_SOUNDBIAS, bias);
        fx.advance(25_000);
        fx.check();
    }
}

#[test]
fn disable_clears_registers_and_reenable() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_LO, 0x77FF);
    fx.write_reg(REG_SOUNDCNT_HI, 0xBB02);
    fx.write_reg(REG_SOUND1CNT_LO, 0x0012);
    fx.write_reg(REG_SOUND1CNT_HI, 0x8100 | 0x00A0);
    fx.write_reg(REG_SOUND1CNT_X, 0x8400 | 0x0400);
    fx.write_reg(REG_SOUND2CNT_LO, 0x0020);
    fx.write_reg(REG_SOUND2CNT_HI, 0x4100);
    fx.write_reg(REG_SOUND2CNT_HI, 0xC300);
    fx.write_reg(REG_SOUND3CNT_LO, 0x0080);
    fx.write_reg(REG_SOUND3CNT_HI, 0x2000);
    fx.write_reg(REG_SOUND3CNT_X, 0x8700);
    fx.write_reg(REG_SOUND4CNT_LO, 0x003F);
    fx.write_reg(REG_SOUND4CNT_HI, 0xC0F0);
    fx.write_io(0x060, 0x1234);
    fx.write_io(0x082, 0xABCD);
    fx.advance(60_000);
    fx.check();

    fx.write_reg(REG_SOUNDCNT_X, 0x0000);
    fx.check();
    // The C unit clears 0x060..0x080 and the high byte of 0x082.
    let state = fx.oracle_state();
    for index in (0x060..0x082).step_by(2) {
        assert_eq!(state.io[index >> 1], 0, "IO {index:#x} should be cleared");
    }
    assert_eq!(state.io[REG_SOUNDCNT_HI_INDEX] & 0x00FF, 0);
    assert_eq!(state.psg_enable, 0);
    assert_eq!(state.ch3_size, 0);
    assert_eq!(state.ch3_bank, 0);
    assert_eq!(state.ch3_volume, 0);
    assert_eq!(state.volume, 0);
    assert_eq!(state.volume_ch_a, 0);
    assert_eq!(state.volume_ch_b, 0);

    fx.advance(40_000);
    fx.check();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.check();
    assert_eq!(fx.oracle_state().frame, 7);
    fx.advance(120_000);
    fx.check();
}

#[test]
fn stream_seams_and_rate_changes() {
    let mut fx = Fx::with_stream(true, true, true, true);
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_HI, 0x0302);
    fx.write_reg(REG_SOUND1CNT_HI, 0x8100 | 0x00A0);
    fx.write_reg(REG_SOUND1CNT_X, 0x8400);
    fx.advance(80_000);
    fx.check();

    // Disable the rate and frame hooks; the sample bytes must not change.
    fx.set_stream(true, false, false, true);
    fx.write_reg(REG_SOUND1CNT_X, 0x8400 | 0x0200);
    fx.advance(60_000);
    fx.check();

    // No stream at all.
    fx.set_stream(false, false, false, false);
    fx.advance(60_000);
    fx.write_reg(REG_SOUNDBIAS, 0x4000);
    fx.advance(60_000);
    fx.check();
}

#[test]
fn mixer_volume_and_bias_application() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    for volume in 0..4u16 {
        for psg_volume in [0u16, 1, 3, 5, 7] {
            fx.write_reg(
                REG_SOUNDCNT_HI,
                (volume & 3) | (psg_volume << 8) | (psg_volume << 12) | 0x0003,
            );
            fx.write_reg(REG_SOUNDCNT_LO, 0x77FF);
            fx.write_reg(REG_SOUND1CNT_LO, 0x0011);
            fx.write_reg(REG_SOUND1CNT_HI, 0x8100 | 0x00A0);
            fx.write_reg(REG_SOUND1CNT_X, 0x8400 | 0x0300);
            fx.write_reg(REG_SOUND2CNT_LO, 0x0022);
            fx.write_reg(REG_SOUND2CNT_HI, 0xC300);
            fx.write_reg(REG_SOUNDBIAS, 0x0200 | (volume << 14));
            fx.advance(20_000);
            fx.check();
        }
    }
}

#[test]
fn reset_mid_stream() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_LO, 0x77FF);
    fx.write_reg(REG_SOUNDCNT_HI, 0xBB02);
    fx.write_reg(REG_SOUND1CNT_HI, 0x8100 | 0x00A0);
    fx.write_reg(REG_SOUND1CNT_X, 0x8400);
    fx.write_fifo(REG_FIFO_A_LO, 0x1234_5678);
    fx.advance(70_000);
    fx.check();

    // Change the sample rate, then reset: sampleInterval returns to its default and the
    // stream's audioRateChanged hook fires with the restored rate.
    fx.write_reg(REG_SOUNDBIAS, 0x8000);
    fx.advance(30_000);
    fx.check();
    let rates_before = fx.host.rates.len();

    // Real core reset order: clear the timing schedule, then reset the hardware.
    fx.timing_clear();
    fx.reset();
    fx.check();
    assert_eq!(fx.oracle_state().soundbias, 0x200);
    assert_eq!(fx.oracle_state().fifo_write, [0, 0]);
    assert_eq!(fx.oracle_state().fifo_read, [0, 0]);
    assert_eq!(fx.oracle_state().dma_source, [1, 2]);
    assert!(fx.host.rates.len() > rates_before);
    assert_eq!(fx.oracle_state().sample_interval, 512);

    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUND1CNT_HI, 0x8100 | 0x00F0);
    fx.write_reg(REG_SOUND1CNT_X, 0x8400);
    fx.advance(90_000);
    fx.check();
}

#[test]
fn direct_sample_and_fifo_timestamps() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_HI, 0x0F02);
    fx.write_reg(REG_SOUNDBIAS, 0x8000 | 0x0102);
    for i in 0..12u32 {
        fx.write_fifo(REG_FIFO_A_LO, 0x7F7F_7F7F ^ i);
        fx.write_fifo(REG_FIFO_B_LO, 0x2020_2020 | i);
    }
    for step in 0..200 {
        let delta = (step * 137) % 4000;
        fx.advance(delta);
        let timestamp = fx.host.current_time() + (step % 17);
        fx.sample(timestamp);
        fx.sample_fifo(step % 2, (step * 11) % 31);
        if step % 10 == 0 {
            fx.check();
        }
    }
    fx.check();
}

#[test]
fn force_disable_channels() {
    let mut fx = Fx::new();
    fx.write_reg(REG_SOUNDCNT_X, 0x0080);
    fx.write_reg(REG_SOUNDCNT_LO, 0x77FF);
    fx.write_reg(REG_SOUNDCNT_HI, 0xBB02);
    fx.write_reg(REG_SOUND1CNT_HI, 0x8100 | 0x00A0);
    fx.write_reg(REG_SOUND1CNT_X, 0x8400);
    fx.write_reg(REG_SOUND2CNT_HI, 0xC300);
    fx.advance(50_000);
    fx.check();

    // forceDisableChA/B are emulator-facing switches (used by the MP2K HLE).
    fx.set_force_disable(true, false);
    fx.advance(50_000);
    fx.check();
    fx.set_force_disable(false, true);
    fx.advance(50_000);
    fx.check();
    fx.set_force_disable(true, true);
    fx.advance(50_000);
    fx.check();
    fx.set_force_disable(false, false);
    fx.advance(50_000);
    fx.check();
}
