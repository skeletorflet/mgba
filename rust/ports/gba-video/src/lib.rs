#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA video unit, from `src/gba/video.c`.
//!
//! [`Video`] owns the scanline position, the display status interrupt logic and the one
//! `mTimingEvent` that drives the horizontal/vertical counter. [`VideoHost`] is the seam to the
//! rest of the machine: the I/O registers, the memory map's palette/VRAM/OAM byte storage, the
//! cycle delta of the CPU (`mTiming::relativeCycles`), interrupt requests, and the DMA, frame and
//! interrupt callbacks `video.c` invokes. [`VideoRenderer`] is the rendering seam; the only
//! renderer the original file defines, [`DummyRenderer`], is ported here with its exact register
//! masks.
//!
//! Timing preserves the C event schedule: the video event runs every 1008 cycles in the drawing
//! portion (starting the Hblank callback), then 224 cycles later the Hblank callback starts the
//! next scanline. `tick` advances the master clock and drains due events in the same order as
//! `mTimingTick`, so callbacks that reschedule themselves (or schedule with a negative delay)
//! behave exactly like the C scheduler.
//!
//! Out of scope, like the audio seam in the timer port:
//!
//! - `GBAVideoDeinit`'s memory release is the host's, since the host owns the memory.
//! - The renderer cache (`mCacheSet`) pointer is not modelled; `video.c` only forwards it in the
//!   dummy renderer and in `GBAVideoAssociateRenderer`, and the oracle keeps it `NULL`.
//! - The renderer `init`/`deinit` hooks are Rust construction/destruction; `associate_renderer`
//!   performs the reset and register replay, and returns the previous renderer.
//! - `GBAVideoDummyRendererSaveState`/`LoadState`/`GetPixels`/`PutPixels` do nothing or return
//!   no pixels; only the calls `video.c` makes on a renderer are modelled.

pub mod registers;

pub use registers as reg;

use registers::{
    BG0CNT, BG1CNT, BG2CNT, BG3CNT, DISPCNT, DISPSTAT, STEREOCNT, VCOUNT, bgcnt_256_color,
    dispcnt_bg_enable, dispcnt_forced_blank, dispcnt_mode, dispstat_clear_in_hblank,
    dispstat_clear_in_vblank, dispstat_clear_vcounter, dispstat_fill_in_hblank,
    dispstat_fill_in_vblank, dispstat_fill_vcounter, dispstat_hblank_irq, dispstat_vblank_irq,
    dispstat_vcount_setting, dispstat_vcounter_irq,
};

/// `VIDEO_HDRAW_LENGTH`: drawing cycles in one scanline.
pub const VIDEO_HDRAW_LENGTH: i32 = 1008;
/// `VIDEO_HBLANK_LENGTH`: Hblank cycles in one scanline.
pub const VIDEO_HBLANK_LENGTH: i32 = 224;
/// `VIDEO_VERTICAL_TOTAL_PIXELS`: scanlines per frame, visible and blanking.
pub const VIDEO_VERTICAL_TOTAL_PIXELS: i32 = 228;
/// `VIDEO_VBLANK_PIXELS`: blank scanlines per frame.
pub const VIDEO_VBLANK_PIXELS: i32 = 68;
/// `GBA_VIDEO_VERTICAL_PIXELS`: visible scanlines per frame.
pub const GBA_VIDEO_VERTICAL_PIXELS: i32 = 160;

/// `GBA_IRQ_VBLANK`.
pub const GBA_IRQ_VBLANK: u8 = 0x0;
/// `GBA_IRQ_HBLANK`.
pub const GBA_IRQ_HBLANK: u8 = 0x1;
/// `GBA_IRQ_VCOUNTER`.
pub const GBA_IRQ_VCOUNTER: u8 = 0x2;

/// `GBA_SIZE_PALETTE_RAM`.
pub const GBA_SIZE_PALETTE_RAM: usize = 0x400;
/// `GBA_SIZE_VRAM`.
pub const GBA_SIZE_VRAM: usize = 0x18000;
/// `GBA_SIZE_OAM`.
pub const GBA_SIZE_OAM: usize = 0x400;

/// `GBAVideoObjSizes`: OBJ width and height, indexed by shape/size.
pub const GBA_VIDEO_OBJ_SIZES: [[i32; 2]; 16] = [
    [8, 8],
    [16, 16],
    [32, 32],
    [64, 64],
    [16, 8],
    [32, 8],
    [32, 16],
    [64, 32],
    [8, 16],
    [8, 32],
    [16, 32],
    [32, 64],
    [0, 0],
    [0, 0],
    [0, 0],
    [0, 0],
];

/// `mTimingEvent::priority` of the video event.
pub const VIDEO_EVENT_PRIORITY: u32 = 8;

/// `GBA_VSTALL_T4`.
const fn vstall_t4(background: u32) -> u32 {
    0x011 << background
}

/// `GBA_VSTALL_T8`.
const fn vstall_t8(background: u32) -> u32 {
    0x010 << background
}

/// `GBA_VSTALL_A2`.
const VSTALL_A2: u32 = 0x100;
/// `GBA_VSTALL_A3`.
const VSTALL_A3: u32 = 0x200;
/// `GBA_VSTALL_B`.
const VSTALL_B: u32 = 0x400;

/// Which callback `video.c` currently has installed in `struct GBAVideo::event`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EventMode {
    /// `_startHdraw`: the drawing portion of a scanline is ending.
    StartHdraw,
    /// `_startHblank`: the Hblank portion of a scanline is ending.
    #[default]
    StartHblank,
}

impl EventMode {
    /// The mode number `GBASerializedVideoFlags` stores for this callback.
    #[must_use]
    pub const fn serialized_mode(self) -> u32 {
        match self {
            Self::StartHdraw => 1,
            Self::StartHblank => 2,
        }
    }
}

/// The machine the video unit runs on.
///
/// I/O addresses are byte offsets in the GBA I/O block (`GBA_REG_*`). Palette, VRAM and OAM
/// addresses are offsets inside each region, as the C code indexes `video.palette`,
/// `video.vram` and `video.oam.raw`. The host owns that memory: `video.c` owns it in C only
/// because it is the machine's storage provider.
///
/// The timing seam is [`cycle_delta`](Self::cycle_delta); [`Video`] owns the event deadline and
/// exposes the same schedule as `mTimingSchedule`/`mTimingNextEvent`.
pub trait VideoHost {
    /// Reads an I/O word (`memory.io[address >> 1]`).
    fn read_io(&self, address: u16) -> u16;
    /// Writes an I/O word.
    fn write_io(&mut self, address: u16, value: u16);

    /// Reads a VRAM byte.
    fn read_vram(&self, address: u32) -> u8;
    /// Writes a VRAM byte.
    fn write_vram(&mut self, address: u32, value: u8);
    /// Reads a palette RAM byte.
    fn read_pram(&self, address: u32) -> u8;
    /// Writes a palette RAM byte.
    fn write_pram(&mut self, address: u32, value: u8);
    /// Reads an OAM byte.
    fn read_oam(&self, address: u32) -> u8;
    /// Writes an OAM byte.
    fn write_oam(&mut self, address: u32, value: u8);

    /// Whether the BIOS was loaded in full (`memory.fullBios`), selecting the reset scanline.
    fn full_bios(&self) -> bool;

    /// The host cycle offset from the scheduler's master clock (`mTiming::relativeCycles`).
    fn cycle_delta(&self) -> i32;

    /// Raises `irq`, `cycles_late` cycles after the event that caused it (`GBARaiseIRQ`).
    fn raise_irq(&mut self, irq: u8, cycles_late: u32);

    /// `GBADMARunHblank`; `cycles_late` is the negative of the scheduler's lateness.
    fn dma_hblank(&mut self, _cycles_late: i32) {}
    /// `GBADMARunVblank`; `cycles_late` is the negative of the scheduler's lateness.
    fn dma_vblank(&mut self, _cycles_late: i32) {}
    /// `GBADMARunDisplayStart`; `cycles_late` is the negative of the scheduler's lateness.
    fn dma_display_start(&mut self, _cycles_late: i32) {}

    /// `GBAFrameStarted`, called when scanline 0 starts drawing.
    fn frame_started(&mut self) {}
    /// `GBAFrameEnded`, called after the Vblank DMA and IRQ at scanline 160.
    fn frame_ended(&mut self) {}
    /// `mCoreSyncPostFrame`, called at the end of the Vblank event.
    fn post_frame(&mut self) {}
    /// `GBAInterrupt`, called after a frame has been counted.
    fn interrupt(&mut self) {}
}

/// The rendering seam used by `video.c`.
///
/// The C renderer receives pointers to the video memory; here the renderer is handed the host on
/// each scanline, which is where that memory lives. `video.c` itself only calls `reset`,
/// `writeVideoRegister`, `drawScanline` and `finishFrame`; the remaining C renderer entry points
/// are memory-map/cache plumbing and are not part of this unit.
pub trait VideoRenderer {
    /// Resets renderer state (`GBAVideoRenderer::reset`).
    fn reset(&mut self) {}
    /// Applies a video register write and returns the value the I/O block stores
    /// (`GBAVideoRenderer::writeVideoRegister`).
    fn write_video_register(&mut self, _address: u16, value: u16) -> u16 {
        value
    }
    /// Draws one visible scanline (`GBAVideoRenderer::drawScanline`).
    fn draw_scanline<H: VideoHost + ?Sized>(&mut self, _host: &H, _y: i32) {}
    /// Completes the frame (`GBAVideoRenderer::finishFrame`).
    fn finish_frame<H: VideoHost + ?Sized>(&mut self, _host: &H) {}
    /// Palette write notification used by `GBAVideoDeserialize`'s `GBAStore16` calls
    /// (`renderer->writePalette`).
    fn write_palette(&mut self, _address: u32, _value: u16) {}
    /// OAM write notification used by `GBAVideoDeserialize`'s `GBAStore16` calls
    /// (`renderer->writeOAM`).
    fn write_oam(&mut self, _index: u32) {}
}

/// The register masking `GBAVideoDummyRendererWriteVideoRegister` performs.
///
/// Returns the value the I/O block stores for `address` in the video register range. The masks
/// are byte-address based like the C switch.
#[must_use]
pub fn mask_video_register(address: u16, value: u16) -> u16 {
    use registers::{
        BG0HOFS, BG0VOFS, BG1HOFS, BG1VOFS, BG2HOFS, BG2VOFS, BG3HOFS, BG3VOFS, BLDALPHA, BLDCNT,
        WININ, WINOUT,
    };
    match address {
        DISPCNT => value & 0xFFF7,
        BG0CNT | BG1CNT => value & 0xDFFF,
        BG2CNT | BG3CNT => value,
        BG0HOFS | BG0VOFS | BG1HOFS | BG1VOFS | BG2HOFS | BG2VOFS | BG3HOFS | BG3VOFS => {
            value & 0x01FF
        }
        BLDCNT => value & 0x3FFF,
        BLDALPHA => value & 0x1F1F,
        WININ | WINOUT => value & 0x3F3F,
        _ => value,
    }
}

/// `GBAVideoDummyRenderer`: a renderer that only applies the register masks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DummyRenderer;

impl VideoRenderer for DummyRenderer {
    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        mask_video_register(address, value)
    }
}

/// The serialized video state stored by `GBAVideoSerialize`.
///
/// `next_event` is `event.when - mTimingCurrentTime` at save time; `flags` holds the callback
/// mode in its low two bits. The C structure carries these alongside the overall savestate, so
/// [`Video::restore`] also takes the serialized I/O block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoState {
    /// `state->vram`.
    pub vram: Vec<u8>,
    /// `state->oam`.
    pub oam: Vec<u8>,
    /// `state->pram`.
    pub pram: Vec<u8>,
    /// `state->video.nextEvent`.
    pub next_event: u32,
    /// `state->video.flags`.
    pub flags: u32,
    /// `state->video.frameCounter`.
    pub frame_counter: u32,
}

impl VideoState {
    /// A zeroed state, allocating the three memory regions.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            vram: vec![0; GBA_SIZE_VRAM],
            oam: vec![0; GBA_SIZE_OAM],
            pram: vec![0; GBA_SIZE_PALETTE_RAM],
            next_event: 0,
            flags: 0,
            frame_counter: 0,
        }
    }
}

/// The GBA video unit (`struct GBAVideo`).
pub struct Video<R = DummyRenderer> {
    renderer: R,
    vcount: i32,
    stall_mask: u32,
    frame_counter: u32,
    frameskip: i32,
    frameskip_counter: i32,
    event_mode: EventMode,
    scheduled: Option<u32>,
    master_cycles: u32,
}

impl<R: VideoRenderer> Video<R> {
    /// `GBAVideoInit`: stores the renderer but does not reset or render it yet.
    pub fn new(renderer: R) -> Self {
        Self {
            renderer,
            vcount: 0,
            stall_mask: 0,
            frame_counter: 0,
            frameskip: 0,
            frameskip_counter: 0,
            event_mode: EventMode::StartHblank,
            scheduled: None,
            master_cycles: 0,
        }
    }

    /// `GBAVideoReset`: selects the reset scanline from the host's BIOS state, schedules the
    /// first event, clears the video memory and resets the renderer.
    pub fn reset(&mut self, host: &mut impl VideoHost) {
        let (vcount, next_event) = if host.full_bios() {
            (0, VIDEO_HDRAW_LENGTH)
        } else {
            (0x7E, 120)
        };
        self.vcount = vcount;
        host.write_io(VCOUNT, vcount as u16);

        self.event_mode = EventMode::StartHblank;
        self.schedule(host, next_event);

        self.frame_counter = 0;
        self.frameskip_counter = 0;
        self.stall_mask = 0;

        for address in 0..GBA_SIZE_PALETTE_RAM as u32 {
            host.write_pram(address, 0);
        }
        for address in 0..GBA_SIZE_OAM as u32 {
            host.write_oam(address, 0);
        }
        for address in 0..GBA_SIZE_VRAM as u32 {
            host.write_vram(address, 0);
        }

        self.renderer.reset();
    }

    /// `GBAVideoAssociateRenderer`: installs `renderer`, resets it and replays the machine's
    /// current video registers into it. Returns the previous renderer.
    pub fn associate_renderer(&mut self, host: &impl VideoHost, renderer: R) -> R {
        let old = core::mem::replace(&mut self.renderer, renderer);
        self.renderer.reset();
        self.renderer
            .write_video_register(DISPCNT, host.read_io(DISPCNT));
        self.renderer
            .write_video_register(STEREOCNT, host.read_io(STEREOCNT));
        let mut address = BG0CNT;
        while address < 0x56 {
            // video.c skips the reserved halfword at 0x4E; MOSAIC at 0x4C is replayed.
            if address != 0x4E {
                self.renderer
                    .write_video_register(address, host.read_io(address));
            }
            address += 2;
        }
        old
    }

    /// The current renderer.
    #[must_use]
    pub fn renderer(&self) -> &R {
        &self.renderer
    }

    /// The current renderer, mutably.
    pub fn renderer_mut(&mut self) -> &mut R {
        &mut self.renderer
    }

    /// The current scanline (`video.vcount`).
    #[must_use]
    pub fn vcount(&self) -> i32 {
        self.vcount
    }

    /// The VRAM stall mask for the current scanline (`video.stallMask`).
    #[must_use]
    pub fn stall_mask(&self) -> u32 {
        self.stall_mask
    }

    /// Number of completed frames (`video.frameCounter`).
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.frame_counter
    }

    /// Frames between rendered frames (`video.frameskip`).
    #[must_use]
    pub fn frameskip(&self) -> i32 {
        self.frameskip
    }

    /// Sets `video.frameskip`; the next frame boundary adopts it.
    pub fn set_frameskip(&mut self, frameskip: i32) {
        self.frameskip = frameskip;
    }

    /// Frames left before the renderer is asked to complete another frame
    /// (`video.frameskipCounter`).
    #[must_use]
    pub fn frameskip_counter(&self) -> i32 {
        self.frameskip_counter
    }

    /// The callback currently installed in the video event.
    #[must_use]
    pub fn event_mode(&self) -> EventMode {
        self.event_mode
    }

    /// Absolute `when` of the pending event in master cycles (`mTimingEvent::when`).
    #[must_use]
    pub fn event_when(&self) -> Option<u32> {
        self.scheduled
    }

    /// The scheduler's master clock as of the last [`tick`](Self::tick).
    #[must_use]
    pub fn master_cycles(&self) -> u32 {
        self.master_cycles
    }

    /// Cycles from now until the next event (`mTimingNextEvent`), or [`i32::MAX`] when nothing
    /// is scheduled.
    #[must_use]
    pub fn next_event_time(&self, host: &impl VideoHost) -> i32 {
        match self.scheduled {
            None => i32::MAX,
            Some(when) => {
                (when.wrapping_sub(self.master_cycles) as i32).wrapping_sub(host.cycle_delta())
            }
        }
    }

    /// The current DISPCNT (`memory.io[GBA_REG(DISPCNT)]`).
    #[must_use]
    pub fn dispcnt(&self, host: &impl VideoHost) -> u16 {
        host.read_io(DISPCNT)
    }

    /// The display mode bits of DISPCNT (`GBARegisterDISPCNTGetMode`).
    #[must_use]
    pub fn mode(&self, host: &impl VideoHost) -> u16 {
        dispcnt_mode(host.read_io(DISPCNT))
    }

    /// Whether the display is forced blank (`GBARegisterDISPCNTIsForcedBlank`).
    #[must_use]
    pub fn forced_blank(&self, host: &impl VideoHost) -> bool {
        dispcnt_forced_blank(host.read_io(DISPCNT))
    }

    /// Whether background `bg` is enabled (`GBARegisterDISPCNTIsBgNEnable`).
    #[must_use]
    pub fn bg_enabled(&self, host: &impl VideoHost, bg: u16) -> bool {
        dispcnt_bg_enable(host.read_io(DISPCNT), bg)
    }

    /// Whether the display is in a bitmap mode (3, 4 or 5).
    #[must_use]
    pub fn is_bitmap_mode(&self, host: &impl VideoHost) -> bool {
        matches!(self.mode(host), 3..=5)
    }

    /// A video register write as `GBAIOWrite` routes it: `DISPSTAT` goes through
    /// [`write_dispstat`](Self::write_dispstat), `VCOUNT` is read-only, and every other register
    /// below the sound block is sent to the renderer, whose return value is stored.
    ///
    /// Addresses outside the video block are stored unchanged; the machine's I/O dispatcher
    /// would route those to their own units.
    pub fn write_register(&mut self, host: &mut impl VideoHost, address: u16, value: u16) {
        if address == DISPSTAT {
            let value = self.write_dispstat(host, value);
            host.write_io(DISPSTAT, value);
        } else if address == VCOUNT {
            // Read-only; io.c logs and drops the write.
        } else if reg::is_video_register(address) {
            let value = self.renderer.write_video_register(address, value);
            host.write_io(address, value);
        } else {
            host.write_io(address, value);
        }
    }

    /// `GBAVideoWriteDISPSTAT`: keeps the three status bits, takes the interrupt enables and
    /// VCOUNT setting from `value`, and edge-triggers the VCOUNT IRQ when the setting matches the
    /// current scanline.
    pub fn write_dispstat(&mut self, host: &mut impl VideoHost, value: u16) -> u16 {
        let mut dispstat = (host.read_io(DISPSTAT) & 0x7) | (value & 0xFFF8);
        if self.vcount as u16 == dispstat_vcount_setting(dispstat) {
            if dispstat_vcounter_irq(dispstat) && !reg::dispstat_vcounter(dispstat) {
                host.raise_irq(GBA_IRQ_VCOUNTER, 0);
            }
            dispstat = dispstat_fill_vcounter(dispstat);
        } else {
            dispstat = dispstat_clear_vcounter(dispstat);
        }
        dispstat
    }

    /// Advances the master clock by `cycles` and fires every event that becomes due
    /// (`mTimingTick`).
    ///
    /// Returns the cycle distance to the next pending event relative to the current time and
    /// host delta.
    pub fn tick(&mut self, host: &mut impl VideoHost, cycles: i32) -> i32 {
        self.master_cycles = self.master_cycles.wrapping_add(cycles as u32);
        while let Some(when) = self.scheduled {
            let delta = when.wrapping_sub(self.master_cycles) as i32;
            if delta > 0 {
                break;
            }
            self.scheduled = None;
            let cycles_late = self.master_cycles.wrapping_sub(when);
            match self.event_mode {
                EventMode::StartHdraw => self.start_hdraw(host, cycles_late),
                EventMode::StartHblank => self.start_hblank(host, cycles_late),
            }
        }
        self.next_event_time(host)
    }

    /// `GBAVideoSerialize`: copies the video memory and event state into `state`.
    #[must_use]
    pub fn snapshot(&self, host: &impl VideoHost) -> VideoState {
        let mut vram = Vec::with_capacity(GBA_SIZE_VRAM);
        for address in 0..GBA_SIZE_VRAM as u32 {
            vram.push(host.read_vram(address));
        }
        let mut oam = Vec::with_capacity(GBA_SIZE_OAM);
        for address in 0..GBA_SIZE_OAM as u32 {
            oam.push(host.read_oam(address));
        }
        let mut pram = Vec::with_capacity(GBA_SIZE_PALETTE_RAM);
        for address in 0..GBA_SIZE_PALETTE_RAM as u32 {
            pram.push(host.read_pram(address));
        }
        let current = self.master_cycles.wrapping_add(host.cycle_delta() as u32);
        let next_event = self.scheduled.unwrap_or(0).wrapping_sub(current);
        VideoState {
            vram,
            oam,
            pram,
            next_event,
            flags: self.event_mode.serialized_mode(),
            frame_counter: self.frame_counter,
        }
    }

    /// `GBAVideoDeserialize`: restores the video memory, frame counter, event callback and
    /// deadline, and the scanline.
    ///
    /// `io` is the serialized I/O block (`state->io`), from which the C code loads `DISPSTAT`,
    /// `DISPCNT` and `VCOUNT`. `version_magic` selects the pre-v7 field location: those states
    /// reuse `audio.lastSample` for the pending event, passed as `legacy_next_event`.
    pub fn restore(
        &mut self,
        host: &mut impl VideoHost,
        state: &VideoState,
        io: &[u16; reg::IO_WORDS],
        version_magic: u32,
        legacy_next_event: i32,
    ) {
        for (address, &byte) in state.vram.iter().enumerate() {
            host.write_vram(address as u32, byte);
        }

        for (index, pair) in state.oam.as_chunks::<2>().0.iter().enumerate() {
            let address = (index * 2) as u32;
            let value = u16::from_le_bytes([pair[0], pair[1]]);
            let old = u16::from_le_bytes([host.read_oam(address), host.read_oam(address + 1)]);
            host.write_oam(address, pair[0]);
            host.write_oam(address + 1, pair[1]);
            if value != old {
                self.renderer
                    .write_oam((address & (GBA_SIZE_OAM as u32 - 2)) >> 1);
            }
        }

        for (index, pair) in state.pram.as_chunks::<2>().0.iter().enumerate() {
            let address = (index * 2) as u32;
            let value = u16::from_le_bytes([pair[0], pair[1]]);
            let old = u16::from_le_bytes([host.read_pram(address), host.read_pram(address + 1)]);
            host.write_pram(address, pair[0]);
            host.write_pram(address + 1, pair[1]);
            if value != old {
                self.renderer
                    .write_palette(address & (GBA_SIZE_PALETTE_RAM as u32 - 2), value);
            }
        }

        self.frame_counter = state.frame_counter;
        self.stall_mask = 0;

        let dispstat = io[(DISPSTAT >> 1) as usize];
        self.event_mode = match state.flags & 0x3 {
            1 | 3 => EventMode::StartHdraw,
            2 => {
                self.stall_mask = calculate_stall_mask(host, io[(DISPCNT >> 1) as usize]);
                EventMode::StartHblank
            }
            _ => {
                if reg::dispstat_in_hblank(dispstat) {
                    EventMode::StartHdraw
                } else {
                    EventMode::StartHblank
                }
            }
        };

        let when = if version_magic < 0x0100_0007 {
            legacy_next_event
        } else {
            state.next_event as i32
        };
        self.schedule(host, when);

        self.vcount = i32::from(io[(VCOUNT >> 1) as usize]);
        self.renderer.reset();
    }

    /// `mTimingSchedule` with a delay relative to the current time.
    fn schedule(&mut self, host: &impl VideoHost, delay: i32) {
        let when = self
            .master_cycles
            .wrapping_add(host.cycle_delta() as u32)
            .wrapping_add(delay as u32);
        self.scheduled = Some(when);
    }

    /// `_startHdraw`: advances VCOUNT, updates the VCOUNT match and Hblank status, and on the
    /// frame boundary runs the finish-frame, Vblank DMA, IRQ and frame callbacks.
    fn start_hdraw(&mut self, host: &mut impl VideoHost, cycles_late: u32) {
        self.event_mode = EventMode::StartHblank;
        self.schedule(
            host,
            (VIDEO_HDRAW_LENGTH as u32).wrapping_sub(cycles_late) as i32,
        );

        self.vcount += 1;
        if self.vcount == VIDEO_VERTICAL_TOTAL_PIXELS {
            self.vcount = 0;
        }
        host.write_io(VCOUNT, self.vcount as u16);

        if self.vcount < GBA_VIDEO_VERTICAL_PIXELS {
            self.stall_mask = calculate_stall_mask(host, host.read_io(DISPCNT));
        }

        let mut dispstat = host.read_io(DISPSTAT);
        dispstat = dispstat_clear_in_hblank(dispstat);
        if self.vcount as u16 == dispstat_vcount_setting(dispstat) {
            dispstat = dispstat_fill_vcounter(dispstat);
            if dispstat_vcounter_irq(dispstat) {
                host.raise_irq(GBA_IRQ_VCOUNTER, cycles_late);
            }
        } else {
            dispstat = dispstat_clear_vcounter(dispstat);
        }
        host.write_io(DISPSTAT, dispstat);

        // State may be recorded during callbacks, so keep it consistent at each call.
        match self.vcount {
            0 => host.frame_started(),
            GBA_VIDEO_VERTICAL_PIXELS => {
                host.write_io(DISPSTAT, dispstat_fill_in_vblank(dispstat));
                if self.frameskip_counter <= 0 {
                    self.renderer.finish_frame(host);
                }
                host.dma_vblank((cycles_late as i32).wrapping_neg());
                if dispstat_vblank_irq(dispstat) {
                    host.raise_irq(GBA_IRQ_VBLANK, cycles_late);
                }
                host.frame_ended();
                host.post_frame();
                self.frameskip_counter -= 1;
                if self.frameskip_counter < 0 {
                    self.frameskip_counter = self.frameskip;
                }
                self.frame_counter += 1;
                host.interrupt();
            }
            v if v == VIDEO_VERTICAL_TOTAL_PIXELS - 1 => {
                host.write_io(DISPSTAT, dispstat_clear_in_vblank(dispstat));
            }
            _ => {}
        }
    }

    /// `_startHblank`: draws the scanline, runs the Hblank and display-start DMAs and raises the
    /// Hblank IRQ. Its six-cycle fudge factor is preserved.
    fn start_hblank(&mut self, host: &mut impl VideoHost, cycles_late: u32) {
        self.event_mode = EventMode::StartHdraw;
        self.schedule(
            host,
            (VIDEO_HBLANK_LENGTH as u32).wrapping_sub(cycles_late) as i32,
        );

        let mut dispstat = host.read_io(DISPSTAT);
        dispstat = dispstat_fill_in_hblank(dispstat);
        if self.vcount < GBA_VIDEO_VERTICAL_PIXELS && self.frameskip_counter <= 0 {
            self.renderer.draw_scanline(host, self.vcount);
        }

        if self.vcount < GBA_VIDEO_VERTICAL_PIXELS {
            host.dma_hblank((cycles_late as i32).wrapping_neg());
        }
        if (2..GBA_VIDEO_VERTICAL_PIXELS + 2).contains(&self.vcount) {
            host.dma_display_start((cycles_late as i32).wrapping_neg());
        }
        if dispstat_hblank_irq(dispstat) {
            host.raise_irq(GBA_IRQ_HBLANK, cycles_late.wrapping_sub(6));
        }
        self.stall_mask = 0;
        host.write_io(DISPSTAT, dispstat);
    }
}

/// `_calculateStallMask`: the tiles/bitmaps read by the enabled backgrounds in this mode.
fn calculate_stall_mask(host: &impl VideoHost, dispcnt: u16) -> u32 {
    if dispcnt_forced_blank(dispcnt) {
        return 0;
    }

    let mut mask = 0;
    let mut background = |bg: u16, tiled_bit: u32| {
        if !dispcnt_bg_enable(dispcnt, bg) {
            return;
        }
        let bgcnt = host.read_io(BG0CNT + bg * 2);
        mask |= if bgcnt_256_color(bgcnt) {
            vstall_t8(tiled_bit)
        } else {
            vstall_t4(tiled_bit)
        };
    };

    match dispcnt_mode(dispcnt) {
        0 => {
            for bg in 0..4 {
                background(bg, u32::from(bg));
            }
        }
        1 => {
            for bg in 0..2 {
                background(bg, u32::from(bg));
            }
            if dispcnt_bg_enable(dispcnt, 2) {
                mask |= VSTALL_A2;
            }
        }
        2 => {
            if dispcnt_bg_enable(dispcnt, 2) {
                mask |= VSTALL_A2;
            }
            if dispcnt_bg_enable(dispcnt, 3) {
                mask |= VSTALL_A3;
            }
        }
        3..=5 if dispcnt_bg_enable(dispcnt, 2) => {
            mask |= VSTALL_B;
        }
        _ => {}
    }
    mask
}
