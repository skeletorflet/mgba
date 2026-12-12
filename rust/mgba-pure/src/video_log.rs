//! GBA `test.mvl` playback for the cinema runner.
//!
//! The player mirrors `GBAVideoLogPlayerCreate` and the GBA proxy renderer's `_parsePacket`
//! (`src/gba/core.c`, `src/gba/extra/proxy.c`): the log's initial savestate seeds VRAM, palette
//! RAM, OAM and the display registers, then the packet stream drives the ported software
//! renderer. Packets are read through [`feature_video_log::Logger`], the same port the recorder
//! uses, so the framing and decompression are shared with the writer.
//!
//! The C player runs a halted GBA in parallel and consumes one frame's packets from the
//! frame-start callback. Playback here does not need the CPU or the scheduler: one
//! [`VideoLogCinema::run_frame`] consumes packets until the `DIRTY_FLUSH` packet that
//! `GBAVideoProxyRendererFinishFrame` records after every frame, which leaves the renderer in
//! the same state the C player compares. Reaching the footer without a frame ends the log.
//!
//! `DIRTY_SCANLINE` also carries the proxy's `disableBG`/`disableOBJ`/highlight overrides. The
//! C proxy only ever fills those from `struct GBAVideoRenderer` fields that stay at their
//! defaults, so the renderer's own defaults are left alone here.

use feature_video_log::{DirtyType, LogContext, Logger, PacketSink};
use gba_serialize::{Savestate, Segment};
use gba_software_renderer::{
    GBA_VIDEO_HORIZONTAL_PIXELS, GBA_VIDEO_VERTICAL_PIXELS, Renderer, RendererHost,
};
use gba_video::{GBA_SIZE_OAM, GBA_SIZE_PALETTE_RAM, GBA_SIZE_VRAM};
use mgba_util::vfs::MemoryFile;

/// `GBA_REG_SOUND1CNT_LO`: the first register the GBA proxy renderer does not handle.
const VIDEO_REGISTER_END: u32 = 0x060;
/// `GBA_REG_DISPSTAT`, replayed into the video unit rather than the renderer.
const DISPSTAT: u32 = 0x004;
/// `GBA_REG_VCOUNT`, replayed into the video unit rather than the renderer.
const VCOUNT: u32 = 0x006;
/// Reserved halfword that `GBAVideoAssociateRenderer` skips.
const RESERVED_VIDEO_REGISTER: u32 = 0x04E;
/// Last valid video register (`GBA_REG_BLDY`).
const LAST_VIDEO_REGISTER: u32 = 0x054;

/// Size of a `DIRTY_VRAM` payload.
const VRAM_BLOCK: usize = 0x1000;

/// The three memory regions the software renderer samples.
struct VideoLogMemory {
    vram: Vec<u8>,
    palette: Vec<u16>,
    oam: Vec<u16>,
}

impl Default for VideoLogMemory {
    fn default() -> Self {
        Self {
            vram: vec![0; GBA_SIZE_VRAM],
            palette: vec![0; GBA_SIZE_PALETTE_RAM / 2],
            oam: vec![0; GBA_SIZE_OAM / 2],
        }
    }
}

impl RendererHost for VideoLogMemory {
    fn vram(&self) -> &[u8] {
        &self.vram
    }

    fn palette(&self) -> &[u16] {
        &self.palette
    }

    fn oam(&self) -> &[u16] {
        &self.oam
    }
}

/// The playback end of the logger: applies each packet to the renderer.
struct VideoLogSink {
    renderer: Renderer,
    memory: VideoLogMemory,
    /// Whether a `DIRTY_FRAME` packet was part of the last run.
    framed: bool,
}

impl VideoLogSink {
    fn new() -> Self {
        Self {
            renderer: Renderer::new(),
            memory: VideoLogMemory::default(),
            framed: false,
        }
    }

    /// Seeds the renderer from the log's initial savestate, the way `GBAVideoDeserialize`
    /// followed by the renderer association's register replay does.
    fn apply_initial_state(&mut self, initial: &[u8]) -> Result<(), String> {
        let mut io = [0u16; VIDEO_REGISTER_END as usize / 2];
        if !initial.is_empty() {
            let state = Savestate::from_slice(initial)
                .map_err(|error| format!("invalid video log initial state: {error}"))?;
            self.memory
                .vram
                .copy_from_slice(state.segment(Segment::Vram));
            for (slot, pair) in self
                .memory
                .palette
                .iter_mut()
                .zip(state.segment(Segment::Palette).as_chunks::<2>().0)
            {
                *slot = u16::from_le_bytes(*pair);
            }
            for (slot, pair) in self
                .memory
                .oam
                .iter_mut()
                .zip(state.segment(Segment::Oam).as_chunks::<2>().0)
            {
                *slot = u16::from_le_bytes(*pair);
            }
            for (slot, pair) in io
                .iter_mut()
                .zip(state.segment(Segment::Io).as_chunks::<2>().0)
            {
                *slot = u16::from_le_bytes(*pair);
            }
        }

        self.renderer.init(&self.memory);
        // `GBAVideoAssociateRenderer`: DISPCNT, STEREOCNT, then BG/window/blend registers.
        for address in (0..=LAST_VIDEO_REGISTER).step_by(2) {
            if address == DISPSTAT || address == VCOUNT || address == RESERVED_VIDEO_REGISTER {
                continue;
            }
            self.renderer
                .write_video_register(address, io[(address >> 1) as usize]);
        }
        Ok(())
    }
}

impl PacketSink for VideoLogSink {
    fn parse_packet(&mut self, packet: &feature_video_log::DirtyInfo, logger: &mut Logger) -> bool {
        match packet.kind {
            DirtyType::Register => {
                if packet.address < VIDEO_REGISTER_END {
                    self.renderer
                        .write_video_register(packet.address, packet.value as u16);
                }
            }
            DirtyType::Palette => {
                if (packet.address as usize) < GBA_SIZE_PALETTE_RAM {
                    let index = (packet.address >> 1) as usize;
                    self.memory.palette[index] = packet.value as u16;
                    self.renderer
                        .write_palette(packet.address, packet.value as u16);
                }
            }
            DirtyType::Oam => {
                if ((packet.address as usize) << 1) < GBA_SIZE_OAM {
                    self.memory.oam[packet.address as usize] = packet.value as u16;
                    self.renderer.write_oam(packet.address);
                }
            }
            DirtyType::Vram => {
                let address = packet.address as usize;
                if address <= GBA_SIZE_VRAM - VRAM_BLOCK {
                    let _ = logger.read_data(
                        &mut self.memory.vram[address..address + VRAM_BLOCK],
                        true,
                    );
                    self.renderer.write_vram(packet.address);
                } else {
                    logger.discard_data(VRAM_BLOCK, true);
                }
            }
            DirtyType::Scanline => {
                if (packet.address as usize) < GBA_VIDEO_VERTICAL_PIXELS {
                    self.renderer
                        .draw_scanline(&self.memory, packet.address as i32);
                }
            }
            DirtyType::Frame => {
                self.renderer.finish_frame();
                self.framed = true;
            }
            // The GBA proxy stops at a flush; range/buffer packets never occur in a GBA log
            // and the proxy's `parsePacket` rejects them too.
            DirtyType::Flush | DirtyType::Range | DirtyType::Buffer | DirtyType::Dummy => {
                return false;
            }
        }
        true
    }
}

/// The `GBAVideoLogPlayerCreate` state the cinema runner drives.
pub(crate) struct VideoLogCinema {
    logger: Logger,
    sink: VideoLogSink,
    frames: u32,
}

impl VideoLogCinema {
    /// Opens `data` as a GBA video log and prepares the renderer from its initial state.
    pub(crate) fn new(data: &[u8]) -> Result<Self, String> {
        let mut context = LogContext::create(None);
        if !context.load(Box::new(MemoryFile::from_bytes(data))) {
            return Err("cannot load video log".to_owned());
        }
        if context.n_channels() == 0 {
            return Err("video log has no channels".to_owned());
        }

        let mut logger = Logger::renderer_create(true);
        logger.set_memory_sizes(GBA_SIZE_VRAM, GBA_SIZE_OAM, GBA_SIZE_PALETTE_RAM);
        logger.renderer_init();
        if !logger.attach(&context, 0) {
            return Err("cannot attach the video log channel".to_owned());
        }

        let mut sink = VideoLogSink::new();
        sink.apply_initial_state(&context.initial_state())?;
        Ok(Self {
            logger,
            sink,
            frames: 0,
        })
    }

    /// Consumes one frame's packet run; `false` when the log has no more frames.
    pub(crate) fn run_frame(&mut self) -> bool {
        self.sink.framed = false;
        let _ = self.logger.run(&mut self.sink, false);
        if !self.sink.framed {
            return false;
        }
        self.frames = self.frames.wrapping_add(1);
        true
    }

    /// The number of frames replayed so far.
    pub(crate) fn frame_counter(&self) -> u32 {
        self.frames
    }

    /// The visible frame size, in pixels.
    pub(crate) const fn frame_size(&self) -> (usize, usize) {
        (
            GBA_VIDEO_HORIZONTAL_PIXELS,
            GBA_VIDEO_VERTICAL_PIXELS,
        )
    }

    /// The visible frame, tightly packed at [`Self::frame_size`].
    pub(crate) fn capture(&self) -> Vec<u32> {
        let (_, pixels) = self.sink.renderer.get_pixels();
        pixels.to_vec()
    }
}
