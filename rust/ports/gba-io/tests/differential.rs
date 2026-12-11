//! Differential tests against `src/gba/io.c`, driven through the real unit files.
//!
//! `build.rs` compiles `io.c` together with `timer.c`, `dma.c`, `video.c`, `audio.c`,
//! `gb/audio.c`, `sio.c` and the GBP driver, so every arm exercises the real unit. The Rust host
//! forwards the `IoHost` hooks to the ported `gba-timer`, `gba-dma`, `gba-video`, `gba-audio`
//! and `gba-sio` crates. After every operation the tests compare the full 512-halfword I/O block,
//! the callback log (IRQs, `GBATestIRQ`, HALT/STOP, debug, waitstates, key callbacks, open-bus
//! reads), the keypad/debug/HALT state and the SIO/audio/timer/DMA unit registers.

use std::ffi::c_void;

use gba_audio::{Audio, AudioEvent, AudioHost, DmaFifo, StereoSample};
use gba_dma::{Dma, Gba, SavedataKind};
use gba_io::{Io, IoHost};
use gba_sio::{Sio, SioHost, SioRegister};
use gba_timer::{TimerHost, TimerRegister, Timers};
use gba_video::{DummyRenderer, Video, VideoHost, VideoRenderer};

// ---------------------------------------------------------------------------
// C oracle interface.

const EV_IRQ: i32 = 1;
const EV_TEST_IRQ: i32 = 2;
const EV_HALT: i32 = 3;
const EV_STOP: i32 = 4;
const EV_DEBUG_SEND: i32 = 6;
const EV_WAITSTATES: i32 = 7;
const EV_EWRAM_WAITSTATES: i32 = 8;
const EV_KEYS_READ: i32 = 9;
const EV_READ_KEYS: i32 = 10;
const EV_LOAD_BAD: i32 = 11;
const EV_INTERRUPT: i32 = 12;

unsafe extern "C" {
    fn gio_oracle_new() -> *mut c_void;
    fn gio_oracle_free(handle: *mut c_void);
    fn gio_oracle_write16(handle: *mut c_void, address: u32, value: u16);
    fn gio_oracle_write8(handle: *mut c_void, address: u32, value: u8);
    fn gio_oracle_write32(handle: *mut c_void, address: u32, value: u32);
    fn gio_oracle_read16(handle: *mut c_void, address: u32) -> u16;
    fn gio_oracle_read32(handle: *mut c_void, address: u32) -> u32;
    fn gio_oracle_io(handle: *mut c_void, index: i32) -> u16;
    fn gio_oracle_set_time(handle: *mut c_void, time: i32);
    fn gio_oracle_time(handle: *mut c_void) -> i32;
    fn gio_oracle_event_count(handle: *mut c_void) -> usize;
    fn gio_oracle_event_kind(handle: *mut c_void, index: usize) -> i32;
    fn gio_oracle_event_a(handle: *mut c_void, index: usize) -> u32;
    fn gio_oracle_event_b(handle: *mut c_void, index: usize) -> u32;
    fn gio_oracle_clear_events(handle: *mut c_void);
    fn gio_oracle_set_keys(handle: *mut c_void, active: u16, last: u16, allow_opposing: i32);
    fn gio_oracle_set_key_callback(handle: *mut c_void, present: i32, value: u16, require: i32);
    fn gio_oracle_keys_active(handle: *mut c_void) -> u16;
    fn gio_oracle_keys_last(handle: *mut c_void) -> u16;
    fn gio_oracle_debug_enabled(handle: *mut c_void) -> i32;
    fn gio_oracle_debug_flags(handle: *mut c_void) -> u16;
    fn gio_oracle_debug_string_byte(handle: *mut c_void, offset: usize) -> u8;
    fn gio_oracle_halt_pending(handle: *mut c_void) -> i32;
    fn gio_oracle_set_active_region(handle: *mut c_void, region: i32);
    fn gio_oracle_set_vcount(handle: *mut c_void, vcount: i32);
    fn gio_oracle_set_open_bus(handle: *mut c_void, value: u16);
    fn gio_oracle_audio_enable(handle: *mut c_void) -> i32;
    fn gio_oracle_siocnt(handle: *mut c_void) -> u16;
    fn gio_oracle_rcnt(handle: *mut c_void) -> u16;
    fn gio_oracle_timer_reload(handle: *mut c_void, timer: i32) -> u16;
    fn gio_oracle_timer_flags(handle: *mut c_void, timer: i32) -> u32;
    fn gio_oracle_dma_reg(handle: *mut c_void, dma: i32) -> u32;
    fn gio_oracle_dma_source(handle: *mut c_void, dma: i32) -> u32;
    fn gio_oracle_dma_dest(handle: *mut c_void, dma: i32) -> u32;
    fn gio_oracle_dma_count(handle: *mut c_void, dma: i32) -> u32;
    fn gio_oracle_dma_next_source(handle: *mut c_void, dma: i32) -> u32;
    fn gio_oracle_dma_next_dest(handle: *mut c_void, dma: i32) -> u32;
    fn gio_oracle_dma_when(handle: *mut c_void, dma: i32) -> i32;
    fn gio_oracle_set_halt_pending(handle: *mut c_void, pending: i32);
    fn gio_oracle_set_bios_file(handle: *mut c_void, present: i32);
    fn gio_oracle_reinit_io(handle: *mut c_void);
}

/// C oracle wrapper plus its current observable state.
struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    fn new() -> Self {
        let handle = unsafe { gio_oracle_new() };
        assert!(!handle.is_null(), "oracle allocation failed");
        Self { handle }
    }

    fn write16(&self, address: u32, value: u16) {
        unsafe { gio_oracle_write16(self.handle, address, value) };
    }
    fn write8(&self, address: u32, value: u8) {
        unsafe { gio_oracle_write8(self.handle, address, value) };
    }
    fn write32(&self, address: u32, value: u32) {
        unsafe { gio_oracle_write32(self.handle, address, value) };
    }
    fn read16(&self, address: u32) -> u16 {
        unsafe { gio_oracle_read16(self.handle, address) }
    }
    fn read32(&self, address: u32) -> u32 {
        unsafe { gio_oracle_read32(self.handle, address) }
    }
    fn io(&self, index: usize) -> u16 {
        unsafe { gio_oracle_io(self.handle, index as i32) }
    }
    fn set_time(&self, time: i32) {
        unsafe { gio_oracle_set_time(self.handle, time) };
    }
    fn time(&self) -> i32 {
        unsafe { gio_oracle_time(self.handle) }
    }
    fn events(&self) -> Vec<(i32, u32, u32)> {
        unsafe {
            let count = gio_oracle_event_count(self.handle);
            (0..count)
                .map(|index| {
                    (
                        gio_oracle_event_kind(self.handle, index),
                        gio_oracle_event_a(self.handle, index),
                        gio_oracle_event_b(self.handle, index),
                    )
                })
                .collect()
        }
    }
    fn clear_events(&self) {
        unsafe { gio_oracle_clear_events(self.handle) };
    }
    fn set_keys(&self, active: u16, last: u16, allow_opposing: bool) {
        unsafe {
            gio_oracle_set_keys(self.handle, active, last, i32::from(allow_opposing));
        }
    }
    fn set_key_callback(&self, present: bool, value: u16, require: bool) {
        unsafe {
            gio_oracle_set_key_callback(self.handle, i32::from(present), value, i32::from(require))
        };
    }
    fn keys_active(&self) -> u16 {
        unsafe { gio_oracle_keys_active(self.handle) }
    }
    fn keys_last(&self) -> u16 {
        unsafe { gio_oracle_keys_last(self.handle) }
    }
    fn debug_enabled(&self) -> bool {
        unsafe { gio_oracle_debug_enabled(self.handle) != 0 }
    }
    fn debug_flags(&self) -> u16 {
        unsafe { gio_oracle_debug_flags(self.handle) }
    }
    fn debug_string_byte(&self, offset: usize) -> u8 {
        unsafe { gio_oracle_debug_string_byte(self.handle, offset) }
    }
    fn halt_pending(&self) -> bool {
        unsafe { gio_oracle_halt_pending(self.handle) != 0 }
    }
    fn set_active_region(&self, region: i32) {
        unsafe { gio_oracle_set_active_region(self.handle, region) };
    }
    fn set_vcount(&self, vcount: i32) {
        unsafe { gio_oracle_set_vcount(self.handle, vcount) };
    }
    fn set_open_bus(&self, value: u16) {
        unsafe { gio_oracle_set_open_bus(self.handle, value) };
    }
    fn audio_enable(&self) -> bool {
        unsafe { gio_oracle_audio_enable(self.handle) != 0 }
    }
    fn siocnt(&self) -> u16 {
        unsafe { gio_oracle_siocnt(self.handle) }
    }
    fn rcnt(&self) -> u16 {
        unsafe { gio_oracle_rcnt(self.handle) }
    }
    fn timer_reload(&self, timer: usize) -> u16 {
        unsafe { gio_oracle_timer_reload(self.handle, timer as i32) }
    }
    fn timer_flags(&self, timer: usize) -> u32 {
        unsafe { gio_oracle_timer_flags(self.handle, timer as i32) }
    }
    fn dma_reg(&self, dma: usize) -> u32 {
        unsafe { gio_oracle_dma_reg(self.handle, dma as i32) }
    }
    fn dma_source(&self, dma: usize) -> u32 {
        unsafe { gio_oracle_dma_source(self.handle, dma as i32) }
    }
    fn dma_dest(&self, dma: usize) -> u32 {
        unsafe { gio_oracle_dma_dest(self.handle, dma as i32) }
    }
    fn dma_count(&self, dma: usize) -> u32 {
        unsafe { gio_oracle_dma_count(self.handle, dma as i32) }
    }
    fn dma_next_source(&self, dma: usize) -> u32 {
        unsafe { gio_oracle_dma_next_source(self.handle, dma as i32) }
    }
    fn dma_next_dest(&self, dma: usize) -> u32 {
        unsafe { gio_oracle_dma_next_dest(self.handle, dma as i32) }
    }
    fn dma_when(&self, dma: usize) -> i32 {
        unsafe { gio_oracle_dma_when(self.handle, dma as i32) }
    }
    fn set_halt_pending(&self, pending: bool) {
        unsafe { gio_oracle_set_halt_pending(self.handle, i32::from(pending)) };
    }
    fn set_bios_file(&self, present: bool) {
        unsafe { gio_oracle_set_bios_file(self.handle, i32::from(present)) };
    }
    fn reinit_io(&self) {
        unsafe { gio_oracle_reinit_io(self.handle) };
    }

    fn dump_io(&self) -> Vec<u16> {
        (0..0x200).map(|index| self.io(index)).collect()
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { gio_oracle_free(self.handle) };
    }
}

// ---------------------------------------------------------------------------
// Rust host: the ported units behind the IoHost hooks.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Irq(u8, u32),
    TestIrq(u32),
    Halt,
    Stop,
    DebugSend(u16),
    Waitstates(u16),
    EwramWaitstates(u16),
    KeysRead,
    ReadKeys(u16),
    LoadBad,
    Interrupt,
}

impl Event {
    fn numeric(self) -> (i32, u32, u32) {
        match self {
            Self::Irq(irq, late) => (EV_IRQ, u32::from(irq), late),
            Self::TestIrq(late) => (EV_TEST_IRQ, late, 0),
            Self::Halt => (EV_HALT, 0, 0),
            Self::Stop => (EV_STOP, 0, 0),
            Self::DebugSend(value) => (EV_DEBUG_SEND, u32::from(value), 0),
            Self::Waitstates(value) => (EV_WAITSTATES, u32::from(value), 0),
            Self::EwramWaitstates(value) => (EV_EWRAM_WAITSTATES, u32::from(value), 0),
            Self::KeysRead => (EV_KEYS_READ, 0, 0),
            Self::ReadKeys(value) => (EV_READ_KEYS, u32::from(value), 0),
            Self::LoadBad => (EV_LOAD_BAD, 0, 0),
            Self::Interrupt => (EV_INTERRUPT, 0, 0),
        }
    }
}

macro_rules! take_unit {
    ($host:ident, $field:ident, $unit:ident, $body:expr) => {{
        let mut $unit = $host
            .$field
            .take()
            .expect(concat!(stringify!($field), " missing"));
        let result = $body;
        $host.$field = Some($unit);
        result
    }};
}

const WRAM_SIZE: usize = 0x40000;
const IWRAM_SIZE: usize = 0x8000;
const ROM_SIZE: usize = 0x01000000;
const VRAM_SIZE: usize = 0x18000;
const PALETTE_SIZE: usize = 0x400;
const OAM_SIZE: usize = 0x400;

struct TestHost {
    io: [u16; 0x200],
    time: i32,
    pc: u32,
    dma_pc: u32,
    bus: u32,
    cpu_blocked: bool,
    performing_dma: i32,
    open_bus: u16,
    in_bios: bool,
    has_bios: bool,
    halt_pending: bool,
    keys_active: u16,
    keys_last: u16,
    allow_opposing: bool,
    effective_allow: bool,
    key_callback: Option<(u16, bool)>,
    debug: bool,
    debug_string: [u8; 0x100],
    debug_flags: u16,
    waitstates: u16,
    ewram_waitstates: u16,
    events: Vec<Event>,
    wram: Vec<u8>,
    iwram: Vec<u8>,
    rom: Vec<u8>,
    vram: Vec<u8>,
    pram: Vec<u8>,
    oam: Vec<u8>,
    audio: Option<Audio>,
    sio: Option<Sio>,
    dma: Option<Dma>,
    timers: Option<Timers>,
    video: Option<Video<DummyRenderer>>,
}

impl TestHost {
    fn new() -> Self {
        let mut host = Self {
            io: [0; 0x200],
            time: 0,
            pc: 0x0800_0000,
            dma_pc: 0,
            bus: 0,
            cpu_blocked: false,
            performing_dma: 0,
            open_bus: 0,
            in_bios: false,
            has_bios: false,
            halt_pending: false,
            keys_active: 0,
            keys_last: 0x400,
            allow_opposing: false,
            effective_allow: false,
            key_callback: None,
            debug: false,
            debug_string: [0; 0x100],
            debug_flags: 0,
            waitstates: 0,
            ewram_waitstates: 0,
            events: Vec::new(),
            wram: vec![0; WRAM_SIZE],
            iwram: vec![0; IWRAM_SIZE],
            rom: vec![0; ROM_SIZE],
            vram: vec![0; VRAM_SIZE],
            pram: vec![0; PALETTE_SIZE],
            oam: vec![0; OAM_SIZE],
            audio: None,
            sio: None,
            dma: None,
            timers: None,
            video: None,
        };

        let mut video = Video::new(DummyRenderer);
        video.reset(&mut host);
        host.video = Some(video);

        let mut audio = Audio::new(gba_audio::GBA_AUDIO_SAMPLES);
        audio.reset(&mut host);
        host.audio = Some(audio);

        host.sio = Some(Sio::new());
        host.dma = Some(Dma::new());
        host.timers = Some(Timers::new());

        Io::init(&mut host);
        host
    }

    fn dump_io(&self) -> Vec<u16> {
        self.io.to_vec()
    }

    fn events_numeric(&self) -> Vec<(i32, u32, u32)> {
        self.events.iter().map(|event| event.numeric()).collect()
    }

    fn clear_events(&mut self) {
        self.events.clear();
    }

    fn set_vcount(&mut self, vcount: u16) {
        // `Video` has no direct vcount setter; restore one scanline like the savestate path,
        // then put the I/O word back. `GBAVideoDeserialize` reads VCOUNT from the state but a
        // bare `video.vcount` assignment (what the oracle does) leaves memory.io untouched.
        let index = gba_io::index(gba_io::VCOUNT);
        let saved = self.io[index];
        self.io[index] = vcount;
        let io = self.io;
        let state = gba_video::VideoState::empty();
        take_unit!(
            self,
            video,
            video,
            video.restore(self, &state, &io, 0x0100_0007, 0)
        );
        self.io[index] = saved;
    }

    fn set_bios_file(&mut self, present: bool) {
        self.has_bios = present;
    }

    fn reinit_io(&mut self) {
        Io::init(self);
    }

    fn set_key_callback(&mut self, present: bool, value: u16, require: bool) {
        self.key_callback = if present {
            Some((value, require))
        } else {
            None
        };
    }

    fn load16_mem(&mut self, address: u32) -> u32 {
        match address >> 24 {
            0x02 => {
                let address = (address as usize) & (WRAM_SIZE - 2);
                u32::from(u16::from_le_bytes([
                    self.wram[address],
                    self.wram[address + 1],
                ]))
            }
            0x03 => {
                let address = (address as usize) & (IWRAM_SIZE - 2);
                u32::from(u16::from_le_bytes([
                    self.iwram[address],
                    self.iwram[address + 1],
                ]))
            }
            0x04 => u32::from(Io::read(self, address & 0x00FF_FFFE)),
            0x05 => {
                let address = (address as usize) & (PALETTE_SIZE - 2);
                u32::from(u16::from_le_bytes([
                    self.pram[address],
                    self.pram[address + 1],
                ]))
            }
            0x06 => {
                let address = (address as usize) & (VRAM_SIZE - 2);
                u32::from(u16::from_le_bytes([
                    self.vram[address],
                    self.vram[address + 1],
                ]))
            }
            0x07 => {
                let address = (address as usize) & (OAM_SIZE - 2);
                u32::from(u16::from_le_bytes([
                    self.oam[address],
                    self.oam[address + 1],
                ]))
            }
            0x08..=0x0D => {
                let address = (address as usize) & 0x00FF_FFFE;
                u32::from(u16::from_le_bytes([
                    self.rom[address],
                    self.rom[address + 1],
                ]))
            }
            _ => u32::from(self.open_bus),
        }
    }

    fn load32_mem(&mut self, address: u32) -> u32 {
        match address >> 24 {
            0x02 => {
                let address = (address as usize) & (WRAM_SIZE - 4);
                u32::from_le_bytes(self.wram[address..address + 4].try_into().unwrap())
            }
            0x03 => {
                let address = (address as usize) & (IWRAM_SIZE - 4);
                u32::from_le_bytes(self.iwram[address..address + 4].try_into().unwrap())
            }
            0x04 => {
                let low = u32::from(Io::read(self, address & 0x00FF_FFFC));
                let high = u32::from(Io::read(self, (address & 0x00FF_FFFC) | 2));
                low | (high << 16)
            }
            0x05 => {
                let address = (address as usize) & (PALETTE_SIZE - 4);
                u32::from_le_bytes(self.pram[address..address + 4].try_into().unwrap())
            }
            0x06 => {
                let address = (address as usize) & (VRAM_SIZE - 4);
                u32::from_le_bytes(self.vram[address..address + 4].try_into().unwrap())
            }
            0x07 => {
                let address = (address as usize) & (OAM_SIZE - 4);
                u32::from_le_bytes(self.oam[address..address + 4].try_into().unwrap())
            }
            0x08..=0x0D => {
                let address = (address as usize) & 0x00FF_FFFC;
                u32::from_le_bytes(self.rom[address..address + 4].try_into().unwrap())
            }
            _ => u32::from(self.open_bus),
        }
    }

    fn store16_mem(&mut self, address: u32, value: u16) {
        match address >> 24 {
            0x02 => {
                let address = (address as usize) & (WRAM_SIZE - 2);
                self.wram[address..address + 2].copy_from_slice(&value.to_le_bytes());
            }
            0x03 => {
                let address = (address as usize) & (IWRAM_SIZE - 2);
                self.iwram[address..address + 2].copy_from_slice(&value.to_le_bytes());
            }
            0x04 => Io::write(self, address & 0x00FF_FFFE, value),
            0x05 => {
                let address = (address as usize) & (PALETTE_SIZE - 2);
                self.pram[address..address + 2].copy_from_slice(&value.to_le_bytes());
            }
            0x06 => {
                let address = (address as usize) & (VRAM_SIZE - 2);
                self.vram[address..address + 2].copy_from_slice(&value.to_le_bytes());
            }
            0x07 => {
                let address = (address as usize) & (OAM_SIZE - 2);
                self.oam[address..address + 2].copy_from_slice(&value.to_le_bytes());
            }
            _ => {}
        }
    }

    fn store32_mem(&mut self, address: u32, value: u32) {
        match address >> 24 {
            0x02 => {
                let address = (address as usize) & (WRAM_SIZE - 4);
                self.wram[address..address + 4].copy_from_slice(&value.to_le_bytes());
            }
            0x03 => {
                let address = (address as usize) & (IWRAM_SIZE - 4);
                self.iwram[address..address + 4].copy_from_slice(&value.to_le_bytes());
            }
            0x04 => Io::write32(self, address & 0x00FF_FFFC, value),
            0x05 => {
                let address = (address as usize) & (PALETTE_SIZE - 4);
                self.pram[address..address + 4].copy_from_slice(&value.to_le_bytes());
            }
            0x06 => {
                let address = (address as usize) & (VRAM_SIZE - 4);
                self.vram[address..address + 4].copy_from_slice(&value.to_le_bytes());
            }
            0x07 => {
                let address = (address as usize) & (OAM_SIZE - 4);
                self.oam[address..address + 4].copy_from_slice(&value.to_le_bytes());
            }
            _ => {}
        }
    }

    fn write_debug_byte(&mut self, offset: usize, value: u8) {
        // The C debug-string window only checks the start offset, so a 16/32-bit store at the
        // end of the buffer spills into the next field of struct GBA (`debugFlags`). Mirror
        // that layout: bytes 0x100..0x101 are the low/high bytes of debugFlags.
        if offset < self.debug_string.len() {
            self.debug_string[offset] = value;
        } else if offset < self.debug_string.len() + 2 {
            let shift = 8 * (offset - self.debug_string.len());
            let mask = 0xFFu16 << shift;
            self.debug_flags = (self.debug_flags & !mask) | (u16::from(value) << shift);
        }
    }

    fn write_debug_le16(&mut self, offset: usize, value: u16) {
        let bytes = value.to_le_bytes();
        self.write_debug_byte(offset, bytes[0]);
        self.write_debug_byte(offset + 1, bytes[1]);
    }

    fn write_debug_le32(&mut self, offset: usize, value: u32) {
        let bytes = value.to_le_bytes();
        for (index, byte) in bytes.into_iter().enumerate() {
            self.write_debug_byte(offset + index, byte);
        }
    }
}

impl IoHost for TestHost {
    fn read_io(&self, index: usize) -> u16 {
        self.io[index]
    }

    fn write_io(&mut self, index: usize, value: u16) {
        self.io[index] = value;
    }

    fn video_write_register(&mut self, address: u16, value: u16) -> u16 {
        let video = self.video.as_mut().expect("video");
        video.renderer_mut().write_video_register(address, value)
    }

    fn write_dispstat(&mut self, value: u16) -> u16 {
        take_unit!(self, video, video, video.write_dispstat(self, value))
    }

    fn audio_enabled(&self) -> bool {
        self.audio.as_ref().expect("audio").enable
    }

    fn audio_sample(&mut self) {
        let audio = self.audio.as_mut().expect("audio");
        audio.sample(self.time);
    }

    fn audio_write_sound1cnt_lo(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound1cnt_lo(self, value));
    }
    fn audio_write_sound1cnt_hi(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound1cnt_hi(self, value));
    }
    fn audio_write_sound1cnt_x(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound1cnt_x(self, value));
    }
    fn audio_write_sound2cnt_lo(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound2cnt_lo(self, value));
    }
    fn audio_write_sound2cnt_hi(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound2cnt_hi(self, value));
    }
    fn audio_write_sound3cnt_lo(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound3cnt_lo(self, value));
    }
    fn audio_write_sound3cnt_hi(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound3cnt_hi(self, value));
    }
    fn audio_write_sound3cnt_x(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound3cnt_x(self, value));
    }
    fn audio_write_sound4cnt_lo(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound4cnt_lo(self, value));
    }
    fn audio_write_sound4cnt_hi(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_sound4cnt_hi(self, value));
    }
    fn audio_write_soundcnt_lo(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_soundcnt_lo(self, value));
    }
    fn audio_write_soundcnt_hi(&mut self, value: u16) {
        let audio = self.audio.as_mut().expect("audio");
        audio.write_soundcnt_hi(value);
    }
    fn audio_write_soundcnt_x(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_soundcnt_x(self, value));
    }
    fn audio_write_soundbias(&mut self, value: u16) {
        take_unit!(self, audio, audio, audio.write_soundbias(self, value));
    }
    fn audio_write_wave_ram(&mut self, bank: usize, value: u32) {
        take_unit!(self, audio, audio, audio.write_wave_ram(self, bank, value));
    }
    fn audio_read_wave_ram(&mut self, bank: usize) -> u32 {
        take_unit!(self, audio, audio, audio.read_wave_ram(self, bank))
    }
    fn audio_write_fifo(&mut self, address: u32, value: u32) -> u32 {
        let audio = self.audio.as_mut().expect("audio");
        audio.write_fifo(address, value)
    }

    fn audio_write_nr11(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr11(self, value));
    }
    fn audio_write_nr12(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr12(self, value));
    }
    fn audio_write_nr13(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr13(self, value));
    }
    fn audio_write_nr14(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr14(self, value));
    }
    fn audio_write_nr21(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr21(self, value));
    }
    fn audio_write_nr22(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr22(self, value));
    }
    fn audio_write_nr23(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr23(self, value));
    }
    fn audio_write_nr24(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr24(self, value));
    }
    fn audio_write_nr31(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr31(self, value));
    }
    fn audio_write_nr33(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr33(self, value));
    }
    fn audio_write_nr34(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr34(self, value));
    }
    fn audio_write_nr41(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr41(self, value));
    }
    fn audio_write_nr42(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr42(self, value));
    }
    fn audio_write_nr43(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr43(self, value));
    }
    fn audio_write_nr44(&mut self, value: u8) {
        take_unit!(self, audio, audio, audio.psg.write_nr44(self, value));
    }
    fn audio_set_ch3_volume(&mut self, value: u8) {
        let audio = self.audio.as_mut().expect("audio");
        audio.psg.ch3.volume = i32::from((value >> 5) & 7);
    }

    fn dma_write_sad(&mut self, dma: usize, value: u32) -> u32 {
        take_unit!(self, dma, unit, unit.write_sad(dma, value))
    }
    fn dma_write_dad(&mut self, dma: usize, value: u32) -> u32 {
        take_unit!(self, dma, unit, unit.write_dad(dma, value))
    }
    fn dma_write_cnt_hi(&mut self, dma: usize, value: u16) -> u16 {
        take_unit!(self, dma, unit, unit.write_cnt_hi(self, dma, value))
    }

    fn timer_write_tmcnt_lo(&mut self, timer: usize, value: u16) {
        let timers = self.timers.as_mut().expect("timers");
        timers.write_tmcnt_lo(timer, value);
    }
    fn timer_write_tmcnt_hi(&mut self, timer: usize, value: u16) {
        take_unit!(self, timers, unit, unit.write_tmcnt_hi(self, timer, value));
    }
    fn timer_update_register(&mut self, timer: usize, cycles: i32) {
        take_unit!(self, timers, unit, {
            let _ = unit.read_tmcnt_lo(self, timer);
            let _ = cycles;
        });
    }

    fn sio_write_siocnt(&mut self, value: u16) {
        take_unit!(self, sio, unit, unit.write_siocnt(self, value));
    }
    fn sio_write_rcnt(&mut self, value: u16) {
        let sio = self.sio.as_mut().expect("sio");
        sio.write_rcnt(value);
    }
    fn sio_write_register(&mut self, address: u16, value: u16) -> u16 {
        let register = sio_register(address);
        take_unit!(self, sio, unit, unit.write_register(self, register, value))
    }
    fn sio_read_siocnt(&self) -> u16 {
        self.sio.as_ref().expect("sio").siocnt()
    }
    fn sio_read_rcnt(&self) -> u16 {
        self.sio.as_ref().expect("sio").rcnt()
    }

    fn read_keys(&mut self) {
        self.events.push(Event::KeysRead);
        let mut allow = self.allow_opposing;
        if let Some((value, require)) = self.key_callback {
            self.events.push(Event::ReadKeys(value));
            self.keys_active = value;
            if !allow {
                allow = require;
            }
        }
        self.effective_allow = allow;
    }

    fn keys_active(&self) -> u16 {
        self.keys_active
    }

    fn allow_opposing_directions(&self) -> bool {
        self.effective_allow
    }

    fn keys_last(&self) -> u16 {
        self.keys_last
    }

    fn set_keys_last(&mut self, value: u16) {
        self.keys_last = value;
    }

    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        self.events.push(Event::Irq(irq, cycles_late));
    }

    fn test_irq(&mut self, cycles_late: u32) {
        self.events.push(Event::TestIrq(cycles_late));
    }

    fn in_bios(&self) -> bool {
        self.in_bios
    }

    fn clear_halt_pending(&mut self) {
        self.halt_pending = false;
    }

    fn halt(&mut self) {
        self.events.push(Event::Halt);
    }

    fn stop(&mut self) {
        self.events.push(Event::Stop);
    }

    fn adjust_waitstates(&mut self, value: u16) {
        self.waitstates = value;
        self.events.push(Event::Waitstates(value));
    }

    fn adjust_ewram_waitstates(&mut self, value: u16) {
        self.ewram_waitstates = value;
        self.events.push(Event::EwramWaitstates(value));
    }

    fn debug(&mut self, value: u16) {
        self.debug_flags = value;
        if value & 0x100 != 0 {
            self.events.push(Event::DebugSend(value));
            self.debug_string = [0; 0x100];
        }
        self.debug_flags &= !0x100;
    }

    fn debug_enabled(&self) -> bool {
        self.debug
    }

    fn set_debug_enabled(&mut self, enabled: bool) {
        self.debug = enabled;
    }

    fn write_debug_string16(&mut self, offset: usize, value: u16) {
        self.write_debug_le16(offset, value);
    }

    fn write_debug_string32(&mut self, offset: usize, value: u32) {
        self.write_debug_le32(offset, value);
    }

    fn write_debug_string8(&mut self, offset: usize, value: u8) {
        if offset < self.debug_string.len() {
            self.debug_string[offset] = value;
        }
    }

    fn load_bad(&mut self) -> u16 {
        self.events.push(Event::LoadBad);
        self.open_bus
    }

    fn has_bios_file(&self) -> bool {
        self.has_bios
    }
}

fn sio_register(address: u16) -> SioRegister {
    match address {
        0x120 => SioRegister::Siomulti0,
        0x122 => SioRegister::Siomulti1,
        0x124 => SioRegister::Siomulti2,
        0x126 => SioRegister::Siomulti3,
        0x12A => SioRegister::SiomltSend,
        0x140 => SioRegister::Joycnt,
        0x150 => SioRegister::JoyRecvLo,
        0x152 => SioRegister::JoyRecvHi,
        0x154 => SioRegister::JoyTransLo,
        0x156 => SioRegister::JoyTransHi,
        0x158 => SioRegister::Joystat,
        other => panic!("not a SIO register: {other:03X}"),
    }
}

// AudioHost for the machine half of the host.
impl AudioHost for TestHost {
    fn current_time(&self) -> i32 {
        self.time
    }

    fn schedule(&mut self, _event: AudioEvent, _cycles: i32) {}

    fn deschedule(&mut self, _event: AudioEvent) {}

    fn until(&self, _event: AudioEvent) -> i32 {
        0
    }

    fn read_io16(&self, index: usize) -> u16 {
        self.io[index]
    }

    fn write_io16(&mut self, index: usize, value: u16) {
        self.io[index] = value;
    }

    fn dma_fifo(&self, _channel: i32) -> Option<DmaFifo> {
        None
    }

    fn set_dma_fifo(&mut self, _channel: i32, _dma: DmaFifo) {}

    fn recalculate_dma_cycles(&mut self) {
        if let Some(dma) = self.dma.take() {
            let mut dma = dma;
            dma.recalculate_cycles(self);
            self.dma = Some(dma);
        }
    }

    fn dma_update(&mut self) {
        if let Some(dma) = self.dma.take() {
            let mut dma = dma;
            dma.update(self);
            self.dma = Some(dma);
        }
    }

    fn push_audio(&mut self, _samples: &[StereoSample]) {}

    fn clear_audio_buffer(&mut self) {}

    fn audio_buffer_available(&self) -> usize {
        0
    }

    fn post_audio_frame(&mut self, _left: i16, _right: i16) {}

    fn post_audio_buffer(&mut self, _available: usize) {}

    fn audio_rate_changed(&mut self, _rate: u32) {}

    fn produce_audio(&mut self) -> bool {
        true
    }

    fn interrupt(&mut self) {
        self.events.push(Event::Interrupt);
    }
}

impl SioHost for TestHost {
    fn read_register(&self, register: SioRegister) -> u16 {
        self.io[register.index()]
    }

    fn write_register(&mut self, register: SioRegister, value: u16) {
        self.io[register.index()] = value;
    }

    fn schedule_transfer(&mut self, _cycles: i32) {}

    fn deschedule_transfer(&mut self) {}

    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        self.events.push(Event::Irq(irq, cycles_late));
    }
}

impl TimerHost for TestHost {
    fn read_register(&self, register: TimerRegister) -> u16 {
        let index = match register {
            TimerRegister::Counter(timer) => (0x100 + timer * 4) >> 1,
            TimerRegister::Control(timer) => (0x102 + timer * 4) >> 1,
        };
        self.io[index]
    }

    fn write_register(&mut self, register: TimerRegister, value: u16) {
        let index = match register {
            TimerRegister::Counter(timer) => (0x100 + timer * 4) >> 1,
            TimerRegister::Control(timer) => (0x102 + timer * 4) >> 1,
        };
        self.io[index] = value;
    }

    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        self.events.push(Event::Irq(irq, cycles_late));
    }

    fn cycle_delta(&self) -> i32 {
        self.time
    }
}

impl VideoHost for TestHost {
    fn read_io(&self, address: u16) -> u16 {
        self.io[usize::from(address >> 1)]
    }

    fn write_io(&mut self, address: u16, value: u16) {
        self.io[usize::from(address >> 1)] = value;
    }

    fn read_vram(&self, address: u32) -> u8 {
        self.vram[address as usize]
    }

    fn write_vram(&mut self, address: u32, value: u8) {
        self.vram[address as usize] = value;
    }

    fn read_pram(&self, address: u32) -> u8 {
        self.pram[address as usize]
    }

    fn write_pram(&mut self, address: u32, value: u8) {
        self.pram[address as usize] = value;
    }

    fn read_oam(&self, address: u32) -> u8 {
        self.oam[address as usize]
    }

    fn write_oam(&mut self, address: u32, value: u8) {
        self.oam[address as usize] = value;
    }

    fn full_bios(&self) -> bool {
        false
    }

    fn cycle_delta(&self) -> i32 {
        self.time
    }

    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        self.events.push(Event::Irq(irq, cycles_late));
    }

    fn interrupt(&mut self) {
        self.events.push(Event::Interrupt);
    }
}

impl Gba for TestHost {
    fn io_read(&self, index: usize) -> u16 {
        self.io[index]
    }

    fn io_write(&mut self, index: usize, value: u16) {
        self.io[index] = value;
    }

    fn load16(&mut self, address: u32) -> u32 {
        self.load16_mem(address)
    }

    fn load32(&mut self, address: u32) -> u32 {
        self.load32_mem(address)
    }

    fn store16(&mut self, address: u32, value: u16) {
        self.store16_mem(address, value);
    }

    fn store32(&mut self, address: u32, value: u32) {
        self.store32_mem(address, value);
    }

    fn bus(&self) -> u32 {
        self.bus
    }

    fn set_bus(&mut self, value: u32) {
        self.bus = value;
    }

    fn current_time(&self) -> i32 {
        self.time
    }

    fn schedule_dma_event(&mut self, _delay: i32) {}

    fn deschedule_dma_event(&mut self) {}

    fn configure_dma_event(&mut self, _priority: u32) {}

    fn cpu_pc(&self) -> u32 {
        self.pc
    }

    fn dma_pc(&self) -> u32 {
        self.dma_pc
    }

    fn set_dma_pc(&mut self, pc: u32) {
        self.dma_pc = pc;
    }

    fn set_cpu_blocked(&mut self, blocked: bool) {
        self.cpu_blocked = blocked;
    }

    fn set_performing_dma(&mut self, value: i32) {
        self.performing_dma = value;
    }

    fn set_dma_access(&mut self, _active: bool) {}

    fn raise_irq(&mut self, irq: u32, cycles_late: u32) {
        self.events.push(Event::Irq(irq as u8, cycles_late));
    }

    fn vcount(&self) -> u16 {
        self.video.as_ref().expect("video").vcount() as u16
    }

    fn waitstates_seq32(&self, _region: usize) -> i32 {
        0
    }

    fn waitstates_seq16(&self, _region: usize) -> i32 {
        0
    }

    fn waitstates_nonseq32(&self, _region: usize) -> i32 {
        0
    }

    fn waitstates_nonseq16(&self, _region: usize) -> i32 {
        0
    }

    fn savedata_kind(&self) -> SavedataKind {
        SavedataKind::None
    }

    fn init_eeprom(&mut self) {}

    fn read_eeprom(&mut self) -> u16 {
        0
    }

    fn write_eeprom(&mut self, _value: u16, _size: u32) {}
}

// ---------------------------------------------------------------------------
// Comparison helpers.

fn assert_same_state(oracle: &Oracle, host: &TestHost, context: &str) {
    let c_io = oracle.dump_io();
    let rust_io = host.dump_io();
    for (index, (c, rust)) in c_io.iter().zip(rust_io.iter()).enumerate() {
        assert_eq!(
            c,
            rust,
            "{context}: IO word {index:03X} (address {:#05X}) differs",
            index * 2
        );
    }
    assert_eq!(
        oracle.events(),
        host.events_numeric(),
        "{context}: event log differs"
    );
    assert_eq!(
        oracle.keys_active(),
        host.keys_active(),
        "{context}: keysActive differs"
    );
    assert_eq!(
        oracle.keys_last(),
        host.keys_last(),
        "{context}: keysLast differs"
    );
    assert_eq!(
        oracle.debug_enabled(),
        host.debug,
        "{context}: debug flag differs"
    );
    assert_eq!(
        oracle.debug_flags(),
        host.debug_flags,
        "{context}: debug flags differ"
    );
    for (offset, byte) in host.debug_string.iter().enumerate() {
        assert_eq!(
            oracle.debug_string_byte(offset),
            *byte,
            "{context}: debug string byte {offset:#04X} differs"
        );
    }
    assert_eq!(
        oracle.halt_pending(),
        host.halt_pending,
        "{context}: haltPending differs"
    );
    assert_eq!(oracle.time(), host.time, "{context}: time differs");
    assert_eq!(
        oracle.audio_enable(),
        host.audio.as_ref().expect("audio").enable,
        "{context}: audio enable differs"
    );
    assert_eq!(
        oracle.siocnt(),
        host.sio.as_ref().expect("sio").siocnt(),
        "{context}: SIOCNT differs"
    );
    assert_eq!(
        oracle.rcnt(),
        host.sio.as_ref().expect("sio").rcnt(),
        "{context}: RCNT differs"
    );
    for timer in 0..4 {
        let state = host.timers.as_ref().expect("timers").state(timer);
        assert_eq!(
            oracle.timer_reload(timer),
            state.reload,
            "{context}: timer {timer} reload differs"
        );
        assert_eq!(
            oracle.timer_flags(timer),
            state.flags.raw(),
            "{context}: timer {timer} flags differ"
        );
    }
    for dma in 0..4 {
        let state = host.dma.as_ref().expect("dma").channels[dma];
        assert_eq!(
            oracle.dma_reg(dma),
            u32::from(state.reg),
            "{context}: DMA {dma} reg differs"
        );
        assert_eq!(
            oracle.dma_source(dma),
            state.source,
            "{context}: DMA {dma} source differs"
        );
        assert_eq!(
            oracle.dma_dest(dma),
            state.dest,
            "{context}: DMA {dma} dest differs"
        );
        assert_eq!(
            oracle.dma_count(dma),
            state.next_count as u32,
            "{context}: DMA {dma} next count differs"
        );
        assert_eq!(
            oracle.dma_next_source(dma),
            state.next_source,
            "{context}: DMA {dma} next source differs"
        );
        assert_eq!(
            oracle.dma_next_dest(dma),
            state.next_dest,
            "{context}: DMA {dma} next dest differs"
        );
        assert_eq!(
            oracle.dma_when(dma),
            state.when,
            "{context}: DMA {dma} when differs"
        );
    }
}

// ---------------------------------------------------------------------------
// Tests.

#[test]
fn init_matches_c() {
    let oracle = Oracle::new();
    let host = TestHost::new();
    assert_same_state(&oracle, &host, "init");
}

const DMA_CNT_HI_ADDRESSES: [u32; 4] = [0x0BA, 0x0C6, 0x0D2, 0x0DE];

fn is_dma_cnt_hi(address: u32) -> bool {
    DMA_CNT_HI_ADDRESSES.contains(&address)
}

fn write16(oracle: &Oracle, host: &mut TestHost, address: u32, value: u16) {
    oracle.write16(address, value);
    Io::write(host, address, value);
}

fn write8(oracle: &Oracle, host: &mut TestHost, address: u32, value: u8) {
    oracle.write8(address, value);
    Io::write8(host, address, value);
}

fn write32(oracle: &Oracle, host: &mut TestHost, address: u32, value: u32) {
    oracle.write32(address, value);
    Io::write32(host, address, value);
}

fn read16(oracle: &Oracle, host: &mut TestHost, address: u32) -> u16 {
    let c = oracle.read16(address);
    let rust = Io::read(host, address);
    assert_eq!(c, rust, "read {address:#05X} differs");
    c
}

fn set_time(oracle: &Oracle, host: &mut TestHost, time: i32) {
    oracle.set_time(time);
    host.time = time;
}

#[test]
fn exhaustive_halfword_writes_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    for address in (0..0x400).step_by(2) {
        let mut value = (address as u16).wrapping_mul(0x1234) ^ 0x9E37;
        if is_dma_cnt_hi(address) {
            value &= 0x7FFF;
        }
        write16(&oracle, &mut host, address, value);
        assert_same_state(
            &oracle,
            &host,
            &format!("write16 {address:#05X} = {value:#06X}"),
        );
    }
    for address in (0..0x400).step_by(2) {
        read16(&oracle, &mut host, address);
        assert_same_state(
            &oracle,
            &host,
            &format!("read16 after writes {address:#05X}"),
        );
    }
}

#[test]
fn exhaustive_byte_writes_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    for address in 0..=0x402u32 {
        let mut value = (address as u8).wrapping_mul(37) ^ 0x5A;
        if address & 1 != 0 && is_dma_cnt_hi(address & !1) {
            value &= 0x7F;
        }
        write8(&oracle, &mut host, address, value);
        assert_same_state(
            &oracle,
            &host,
            &format!("write8 {address:#05X} = {value:#04X}"),
        );
    }
    for address in (0..0x400).step_by(2) {
        read16(&oracle, &mut host, address);
        assert_same_state(
            &oracle,
            &host,
            &format!("read16 after byte writes {address:#05X}"),
        );
    }
}

#[test]
fn exhaustive_word_writes_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    for address in (0..0x400u32).step_by(4) {
        let mut value = 0x5A5A_5A5A ^ (address.rotate_left(8));
        if is_dma_cnt_hi(address) {
            value &= 0x7FFF_FFFF;
        }
        write32(&oracle, &mut host, address, value);
        assert_same_state(
            &oracle,
            &host,
            &format!("write32 {address:#05X} = {value:#010X}"),
        );
    }
    for address in (0..0x400).step_by(2) {
        read16(&oracle, &mut host, address);
        assert_same_state(
            &oracle,
            &host,
            &format!("read16 after word writes {address:#05X}"),
        );
    }
}

#[test]
fn exhaustive_reads_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    for address in (0..0x400).step_by(2) {
        let mut value = (address as u16).wrapping_mul(0x4E3B) ^ 0xA55A;
        if is_dma_cnt_hi(address) {
            value &= 0x7FFF;
        }
        write16(&oracle, &mut host, address, value);
    }
    set_time(&oracle, &mut host, 0x1234);
    for address in 0..=0x802u32 {
        if address > 0x400 && address < 0x800 {
            continue;
        }
        read16(&oracle, &mut host, address);
        assert_same_state(&oracle, &host, &format!("read {address:#05X}"));
    }
    // A word read through the memory interface is the two halfword reads combined.
    for address in (0..0x400u32).step_by(4) {
        let c = oracle.read32(address);
        let low = u32::from(Io::read(&mut host, address));
        let high = u32::from(Io::read(&mut host, address | 2));
        assert_eq!(c, low | (high << 16), "word read {address:#05X}");
        assert_same_state(&oracle, &host, &format!("word read {address:#05X}"));
    }
}

#[test]
fn random_sequences_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    let mut seed = 0x1234_5678u32;
    let unused = [
        0x066u32, 0x06A, 0x06E, 0x076, 0x07A, 0x07E, 0x086, 0x08A, 0x136, 0x142, 0x15A, 0x206,
        0x302, 0x20A, 0x300, 0x301, 0x800, 0x802, 0xFFF600, 0xFFF680, 0xFFF700, 0xFFF780,
    ];

    for step in 0..10000 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let value = (seed ^ (seed >> 16)) as u16;
        let wide = seed.rotate_left(7) ^ 0xA5A5_5A5A;
        if step % 9 == 0 {
            set_time(&oracle, &mut host, (seed & 0xFFFF) as i32);
        }
        if step % 500 == 0 {
            oracle.clear_events();
            host.clear_events();
        }
        let choice = seed % 100;
        let address = if choice < 8 {
            unused[(seed as usize >> 8) % unused.len()]
        } else if choice < 12 {
            0x800 + (seed & 2)
        } else {
            let base = (seed >> 8) % 0x400;
            match seed % 4 {
                0 => base & !1,
                1 => base,
                2 => base & !3,
                _ => base | 1,
            }
        };
        match seed % 4 {
            0 => {
                let mut value = value;
                if is_dma_cnt_hi(address & !1) {
                    value &= 0x7FFF;
                }
                write16(&oracle, &mut host, address & !1, value);
            }
            1 => {
                let mut value = value as u8;
                if address & 1 != 0 && is_dma_cnt_hi(address & !1) {
                    value &= 0x7F;
                }
                write8(&oracle, &mut host, address, value);
            }
            2 => {
                let mut value = wide;
                if is_dma_cnt_hi(address & !3) {
                    value &= 0x7FFF_FFFF;
                }
                write32(&oracle, &mut host, address & !3, value);
            }
            _ => {
                read16(&oracle, &mut host, address & !1);
            }
        }
        assert_same_state(
            &oracle,
            &host,
            &format!("random step {step}: op seed {seed:#010X} address {address:#05X}"),
        );
    }
}

#[test]
fn video_and_read_only_masks_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    oracle.set_vcount(0x7E);
    host.set_vcount(0x7E);
    for address in (0..0x60).step_by(2) {
        write16(&oracle, &mut host, address, 0xFFFF);
        assert_same_state(&oracle, &host, &format!("video 0xFFFF {address:#05X}"));
        read16(&oracle, &mut host, address);
        assert_same_state(&oracle, &host, &format!("video read {address:#05X}"));
    }
    // VCOUNT is read-only.
    let vcount = read16(&oracle, &mut host, 0x006);
    write16(&oracle, &mut host, 0x006, 0x1234);
    assert_eq!(read16(&oracle, &mut host, 0x006), vcount);
    assert_same_state(&oracle, &host, "VCOUNT ignored");

    // DISPSTAT matches the scanline: status bits 0-2 are preserved, 3-15 from the write, and
    // the VCounter flag is edge-triggered.
    for vcount in [0x00u16, 0x7E, 0xFF] {
        oracle.set_vcount(i32::from(vcount));
        host.set_vcount(vcount);
        let setting = vcount << 8;
        let value = setting | 0x20 | 0x8;
        write16(&oracle, &mut host, 0x004, value);
        assert_same_state(&oracle, &host, &format!("DISPSTAT vcount {vcount:#04X}"));
        write16(&oracle, &mut host, 0x004, value);
        assert_same_state(
            &oracle,
            &host,
            &format!("DISPSTAT repeat vcount {vcount:#04X}"),
        );
    }
}

#[test]
fn audio_side_effects_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    // Off: writes below SOUNDCNT_HI are ignored.
    for address in (0x60..=0x80).step_by(2) {
        write16(&oracle, &mut host, address, 0xFFFF);
        assert_same_state(&oracle, &host, &format!("audio off {address:#05X}"));
    }
    // Enable and write every sound register.
    write16(&oracle, &mut host, 0x084, 0x0080);
    assert_same_state(&oracle, &host, "audio enable");
    for address in (0x60..=0x8E).step_by(2) {
        write16(&oracle, &mut host, address, 0xFFFF);
        assert_same_state(&oracle, &host, &format!("audio on {address:#05X}"));
    }
    // Byte lanes of every NR register.
    for address in 0x60..=0x8E {
        write8(&oracle, &mut host, address, 0xFF);
        assert_same_state(&oracle, &host, &format!("audio byte {address:#05X}"));
        write8(&oracle, &mut host, address, 0x00);
        assert_same_state(&oracle, &host, &format!("audio byte zero {address:#05X}"));
    }
    // Wave RAM and FIFOs.
    for address in [0x090u32, 0x094, 0x098, 0x09C] {
        write32(&oracle, &mut host, address, 0xDEAD_BEEF);
        assert_same_state(&oracle, &host, &format!("wave RAM {address:#05X}"));
        for half in [address, address + 2] {
            read16(&oracle, &mut host, half);
            assert_same_state(&oracle, &host, &format!("wave read {half:#05X}"));
        }
    }
    for address in [0x0A0u32, 0x0A4] {
        write32(&oracle, &mut host, address, 0x0123_4567);
        assert_same_state(&oracle, &host, &format!("FIFO {address:#05X}"));
        write32(&oracle, &mut host, address, 0x89AB_CDEF);
        assert_same_state(&oracle, &host, &format!("FIFO second {address:#05X}"));
    }
    // Disabling clears the sound registers.
    write16(&oracle, &mut host, 0x084, 0x0000);
    assert_same_state(&oracle, &host, "audio disable");
    for address in (0x60..=0x8E).step_by(2) {
        read16(&oracle, &mut host, address);
        assert_same_state(&oracle, &host, &format!("audio read {address:#05X}"));
    }
}

#[test]
fn dma_side_effects_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    for dma in 0..4usize {
        let sad = 0x0B0 + dma * 12;
        let dad = 0x0B4 + dma * 12;
        let cnt_lo = 0x0B8 + dma * 12;
        let cnt_hi = 0x0BA + dma * 12;
        write32(&oracle, &mut host, sad as u32, 0x1234_5678);
        assert_same_state(&oracle, &host, &format!("DMA{dma} SAD word"));
        write16(&oracle, &mut host, sad as u32 + 2, 0xFEDC);
        assert_same_state(&oracle, &host, &format!("DMA{dma} SAD high"));
        write32(&oracle, &mut host, dad as u32, 0x0E00_0000);
        assert_same_state(&oracle, &host, &format!("DMA{dma} DAD word"));
        write16(&oracle, &mut host, cnt_lo as u32, 0x0002);
        assert_same_state(&oracle, &host, &format!("DMA{dma} CNT_LO"));
        // HBlank timing, IRQ, 16-bit, increment: no transfer until the event fires.
        let control = 0x9000 | 0x0040 | 0x2000;
        write16(&oracle, &mut host, cnt_hi as u32, control);
        assert_same_state(&oracle, &host, &format!("DMA{dma} CNT_HI enable"));
        // NOW timing starts the controller immediately; compare the scheduled state.
        set_time(&oracle, &mut host, 0x40);
        write16(&oracle, &mut host, cnt_hi as u32, 0x8000 | 0x0040);
        assert_same_state(&oracle, &host, &format!("DMA{dma} NOW enable"));
        write16(&oracle, &mut host, cnt_hi as u32, 0x0000);
        assert_same_state(&oracle, &host, &format!("DMA{dma} clear"));
    }
    // Source/destination masks.
    for address in [0x0B0u32, 0x0BC, 0x0C8, 0x0D4] {
        write32(&oracle, &mut host, address, 0xFFFF_FFFF);
        assert_same_state(&oracle, &host, &format!("DMA SAD mask {address:#05X}"));
    }
    for address in [0x0B4u32, 0x0C0, 0x0CC, 0x0D8] {
        write32(&oracle, &mut host, address, 0xFFFF_FFFF);
        assert_same_state(&oracle, &host, &format!("DMA DAD mask {address:#05X}"));
    }
    for address in [0x0BAu32, 0x0C6, 0x0D2, 0x0DE] {
        write16(&oracle, &mut host, address, 0xFFFF);
        assert_same_state(&oracle, &host, &format!("DMA CNT_HI mask {address:#05X}"));
    }
}

#[test]
fn timer_side_effects_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    for timer in 0..4usize {
        let lo = 0x100 + timer * 4;
        let hi = 0x102 + timer * 4;
        for reload in [0x0000u16, 0x0001, 0x8000, 0xFFFF] {
            write16(&oracle, &mut host, lo as u32, reload);
            assert_same_state(
                &oracle,
                &host,
                &format!("timer {timer} reload {reload:#06X}"),
            );
            set_time(&oracle, &mut host, 0x1000 + reload as i32);
            read16(&oracle, &mut host, lo as u32);
            assert_same_state(&oracle, &host, &format!("timer {timer} read {reload:#06X}"));
        }
        for control in [0x0000u16, 0x0080, 0x0081, 0x0084, 0x00C7, 0xFFFF] {
            write16(&oracle, &mut host, hi as u32, control);
            assert_same_state(
                &oracle,
                &host,
                &format!("timer {timer} control {control:#06X}"),
            );
            read16(&oracle, &mut host, lo as u32);
            assert_same_state(
                &oracle,
                &host,
                &format!("timer {timer} read after {control:#06X}"),
            );
        }
    }
    // Cascades: enable count-up on 1-3.
    set_time(&oracle, &mut host, 0x2000);
    for timer in 1..4usize {
        write16(&oracle, &mut host, (0x102 + timer * 4) as u32, 0x0084);
        assert_same_state(&oracle, &host, &format!("timer cascade {timer}"));
    }
    for timer in 0..4usize {
        read16(&oracle, &mut host, (0x100 + timer * 4) as u32);
        assert_same_state(&oracle, &host, &format!("timer cascade read {timer}"));
    }
}

#[test]
fn sio_side_effects_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    for value in [0x0000u16, 0x1000, 0x2000, 0x3000, 0x4000, 0x8000, 0xFFFF] {
        write16(&oracle, &mut host, 0x128, value);
        assert_same_state(&oracle, &host, &format!("SIOCNT {value:#06X}"));
        read16(&oracle, &mut host, 0x128);
        assert_same_state(&oracle, &host, &format!("SIOCNT read {value:#06X}"));
    }
    for value in [0x0000u16, 0x8000, 0xC000, 0xFFFF] {
        write16(&oracle, &mut host, 0x134, value);
        assert_same_state(&oracle, &host, &format!("RCNT {value:#06X}"));
        read16(&oracle, &mut host, 0x134);
        assert_same_state(&oracle, &host, &format!("RCNT read {value:#06X}"));
    }
    for address in [
        0x120u32, 0x122, 0x124, 0x126, 0x12A, 0x140, 0x150, 0x152, 0x154, 0x156, 0x158,
    ] {
        write16(&oracle, &mut host, address, 0xA55A);
        assert_same_state(&oracle, &host, &format!("SIO reg {address:#05X}"));
        read16(&oracle, &mut host, address);
        assert_same_state(&oracle, &host, &format!("SIO read {address:#05X}"));
    }
    // JOY_TRANS sets the TRANS bit in JOYSTAT before forwarding the write.
    write16(&oracle, &mut host, 0x158, 0x0000);
    write16(&oracle, &mut host, 0x154, 0x1234);
    assert_same_state(&oracle, &host, "JOY_TRANS LO");
    write16(&oracle, &mut host, 0x156, 0x5678);
    assert_same_state(&oracle, &host, "JOY_TRANS HI");
    // Reading JOY_RECV clears the RECV bit.
    write16(&oracle, &mut host, 0x158, 0x0002);
    read16(&oracle, &mut host, 0x150);
    assert_same_state(&oracle, &host, "JOY_RECV read");
}

#[test]
fn keypad_matches_c() {
    for allow_opposing in [false, true] {
        for callback in [false, true] {
            for require_opposing in [false, true] {
                let oracle = Oracle::new();
                let mut host = TestHost::new();
                oracle.set_keys(0x03F, 0x400, allow_opposing);
                host.keys_active = 0x03F;
                host.keys_last = 0x400;
                host.allow_opposing = allow_opposing;
                host.set_key_callback(callback, 0x0C3, require_opposing);
                oracle.set_key_callback(callback, 0x0C3, require_opposing);

                read16(&oracle, &mut host, 0x130);
                assert_same_state(
                    &oracle,
                    &host,
                    &format!(
                        "KEYINPUT allow={allow_opposing} cb={callback} req={require_opposing}"
                    ),
                );
                assert_eq!(oracle.keys_active(), host.keys_active);

                for keycnt in [0x0000u16, 0x4000, 0x8000, 0xC000, 0xC03F, 0x403F, 0xFFFF] {
                    write16(&oracle, &mut host, 0x132, keycnt);
                    assert_same_state(
                        &oracle,
                        &host,
                        &format!("KEYCNT {keycnt:#06X} allow={allow_opposing} cb={callback}"),
                    );
                }
                // Second pass to exercise the keysLast edges.
                write16(&oracle, &mut host, 0x132, 0xC03F);
                assert_same_state(&oracle, &host, "KEYCNT repeat");
                write16(&oracle, &mut host, 0x132, 0x403F);
                assert_same_state(&oracle, &host, "KEYCNT OR repeat");
            }
        }
    }
}

#[test]
fn halt_and_stop_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    oracle.set_active_region(0);
    host.in_bios = true;

    // GBAIOInit leaves POSTFLG at 1, so a byte write to 0x300 halts.
    write8(&oracle, &mut host, 0x300, 0x00);
    assert_same_state(&oracle, &host, "HALT via POSTFLG byte");
    write8(&oracle, &mut host, 0x301, 0x00);
    assert_same_state(&oracle, &host, "no further halt when POSTFLG is zero");

    // Restore POSTFLG through GBAIOInit, then stop through HALTCNT.
    oracle.reinit_io();
    host.reinit_io();
    write8(&oracle, &mut host, 0x301, 0x80);
    assert_same_state(&oracle, &host, "STOP via HALTCNT");
    write8(&oracle, &mut host, 0x301, 0x00);
    assert_same_state(&oracle, &host, "POSTFLG outside BIOS is ignored");
    host.in_bios = false;
    oracle.set_active_region(8);
    write16(&oracle, &mut host, 0x300, 1);
    write8(&oracle, &mut host, 0x301, 0x80);
    assert_same_state(&oracle, &host, "POSTFLG/HALTCNT ignored outside BIOS");
}

#[test]
fn irq_and_waitstate_registers_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    for address in [0x200u32, 0x202, 0x208] {
        for value in [0x0000u16, 0x0001, 0x00FF, 0xFFFF] {
            write16(&oracle, &mut host, address, value);
            assert_same_state(
                &oracle,
                &host,
                &format!("IRQ reg {address:#05X} {value:#06X}"),
            );
            read16(&oracle, &mut host, address);
            assert_same_state(&oracle, &host, &format!("IRQ read {address:#05X}"));
        }
    }
    // IF is write-one-to-clear.
    write16(&oracle, &mut host, 0x202, 0xFFFF);
    write16(&oracle, &mut host, 0x202, 0x0005);
    assert_same_state(&oracle, &host, "IF W1C");

    for value in [0x0000u16, 0x0001, 0x1234, 0x5FFF, 0xFFFF] {
        write16(&oracle, &mut host, 0x204, value);
        assert_same_state(&oracle, &host, &format!("WAITCNT {value:#06X}"));
        read16(&oracle, &mut host, 0x204);
        assert_same_state(&oracle, &host, "WAITCNT read");
    }
    for value in [0x0000u16, 0x00FF, 0xFF00, 0xFFFF] {
        write16(&oracle, &mut host, 0x802, value);
        assert_same_state(&oracle, &host, &format!("EXWAITCNT_HI {value:#06X}"));
        read16(&oracle, &mut host, 0x802);
        assert_same_state(&oracle, &host, "EXWAITCNT_HI read");
        read16(&oracle, &mut host, 0x800);
        assert_same_state(&oracle, &host, "EXWAITCNT_LO read");
    }
    // Writes to 0x800 fall through the default arm and are dropped.
    write16(&oracle, &mut host, 0x800, 0x1234);
    assert_same_state(&oracle, &host, "EXWAITCNT_LO write dropped");
}

#[test]
fn debug_registers_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    write16(&oracle, &mut host, 0xFFF780, 0x0000);
    assert_same_state(&oracle, &host, "DEBUG_ENABLE off");
    let mut value = read16(&oracle, &mut host, 0xFFF780);
    assert_eq!(value, 0x0000);
    write16(&oracle, &mut host, 0xFFF780, 0xC0DE);
    assert_same_state(&oracle, &host, "DEBUG_ENABLE on");
    value = read16(&oracle, &mut host, 0xFFF780);
    assert_eq!(value, 0x1DEA);

    for flags in [0x0000u16, 0x0001, 0x0100, 0x0107, 0xFFFF] {
        write16(&oracle, &mut host, 0xFFF700, flags);
        assert_same_state(&oracle, &host, &format!("DEBUG_FLAGS {flags:#06X}"));
    }
    for address in [0xFFF600u32, 0xFFF610, 0xFFF6FE, 0xFFF6FF, 0xFFF700] {
        write16(&oracle, &mut host, address, 0xBEEF);
        assert_same_state(&oracle, &host, &format!("debug string16 {address:#08X}"));
        write8(&oracle, &mut host, address, 0x5A);
        assert_same_state(&oracle, &host, &format!("debug string8 {address:#08X}"));
    }
    // The C window check only looks at the start offset, so 32-bit stores at the end of the
    // buffer spill into debugFlags; the host mirrors that layout.
    for address in [0xFFF600u32, 0xFFF610, 0xFFF6FC, 0xFFF6FE] {
        write32(&oracle, &mut host, address, 0xDEAD_BEEF);
        assert_same_state(&oracle, &host, &format!("debug string32 {address:#08X}"));
    }
    // DEBUG_FLAGS with debug off falls through to the unused-register path.
    write16(&oracle, &mut host, 0xFFF780, 0x0000);
    write16(&oracle, &mut host, 0xFFF700, 0x1234);
    assert_same_state(&oracle, &host, "DEBUG_FLAGS disabled");
}

#[test]
fn unused_registers_match_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    oracle.set_open_bus(0xA5C3);
    host.open_bus = 0xA5C3;
    for address in (0..=0x400u32).step_by(2) {
        read16(&oracle, &mut host, address);
        assert_same_state(
            &oracle,
            &host,
            &format!("unused/open bus read {address:#05X}"),
        );
    }
    for address in [0x20Au32, 0x300, 0x301, 0x302] {
        write16(&oracle, &mut host, address, 0xFFFF);
        read16(&oracle, &mut host, address);
        assert_same_state(&oracle, &host, &format!("special {address:#05X}"));
    }
}

#[test]
fn init_with_bios_file_matches_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    oracle.set_active_region(0);
    host.in_bios = true;
    // Clear POSTFLG (the halt leaves it at 0).
    write8(&oracle, &mut host, 0x300, 0x00);
    assert_same_state(&oracle, &host, "POSTFLG cleared");

    oracle.set_bios_file(true);
    host.set_bios_file(true);
    oracle.reinit_io();
    host.reinit_io();
    assert_same_state(&oracle, &host, "GBAIOInit with BIOS");
    // With a BIOS file, GBAIOInit leaves VCOUNT and POSTFLG untouched.
    assert_eq!(read16(&oracle, &mut host, 0x006), 0x7E);
    assert_eq!(read16(&oracle, &mut host, 0x300), 0);
}

#[test]
fn read_constant_table_matches_c() {
    let oracle = Oracle::new();
    let mut host = TestHost::new();
    for address in (0..=0x802u32).step_by(2) {
        if address > 0x400 && address < 0x800 {
            continue;
        }
        oracle.set_halt_pending(true);
        host.halt_pending = true;
        read16(&oracle, &mut host, address);
        assert_same_state(
            &oracle,
            &host,
            &format!("read-constant classification {address:#05X}"),
        );
    }
    for address in [0xFFF600u32, 0xFFF700, 0xFFF780] {
        oracle.set_halt_pending(true);
        host.halt_pending = true;
        read16(&oracle, &mut host, address);
        assert_same_state(
            &oracle,
            &host,
            &format!("read-constant classification {address:#08X}"),
        );
    }
}
