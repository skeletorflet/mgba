//! `test.mvl` playback for the cinema runner, for both cores.
//!
//! The players mirror `GBAVideoLogPlayerCreate`/`GBVideoLogPlayerCreate` and the proxy
//! renderers' `_parsePacket` (`src/gba/core.c`, `src/gba/extra/proxy.c`, `src/gb/core.c`,
//! `src/gb/extra/proxy.c`): the log's initial savestate seeds the memory and video registers,
//! then the packet stream drives the ported software renderer. Packets are read through
//! [`feature_video_log::Logger`], the same port the recorder uses, so the framing and
//! decompression are shared with the writer.
//!
//! The C players run a halted core in parallel and consume one frame's packets from the
//! frame-start callback. Playback here does not need the CPU or the scheduler: one
//! [`VideoLogCinema::run_frame`]/[`GbVideoLogCinema::run_frame`] consumes packets until the
//! `DIRTY_FLUSH` packet the proxy records after every frame, which leaves the renderer in the
//! same state the C player compares. Reaching the footer without a frame ends the log.
//!
//! `DIRTY_SCANLINE` also carries the GBA proxy's `disableBG`/`disableOBJ`/highlight overrides.
//! The C proxy only ever fills those from `struct GBAVideoRenderer` fields that stay at their
//! defaults, so the renderer's own defaults are left alone here.

use feature_video_log::{DirtyType, LogContext, Logger, PacketSink};
use gb_serialize::{
    GB_SIZE_OAM as GB_OAM_SIZE, GB_SIZE_VRAM as GB_VRAM_SIZE, STATE_SIZE as GB_STATE_SIZE,
    Savestate as GbSavestate, Segment as GbSegment,
};
use gb_software_renderer as gb_sw;
use gb_video::SgbMemory;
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

/// Size of a Game Boy `DIRTY_VRAM` payload.
const GB_VRAM_BLOCK: usize = 0x1000;
/// `sizeof(legacyBuffer)` in the GB proxy: 40 `struct GBObj`.
const GB_OAM_BUFFER: usize = GB_OAM_SIZE as usize;
/// First palette index the GB proxy does not forward (`item->address < 64`).
const GB_PALETTE_ENTRIES: u32 = 64;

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

/// The playback end of a Game Boy log: applies each packet to the ported GB renderer.
///
/// The C `GBVideoProxyRenderer` forwards register/palette/OAM/VRAM writes to the backend,
/// draws scanline ranges with `drawRange`, ends scanlines with `finishScanline` and replays
/// `BUFFER_SGB` payloads through `writeSGBPacket`. The renderer owns VRAM and OAM here, so the
/// proxy's logger buffers are the renderer's own memory.
struct GbVideoLogSink {
    renderer: gb_sw::Renderer<gb_sw::OwnedMemory>,
    /// Whether a `DIRTY_FRAME` packet was part of the last run.
    framed: bool,
}

impl GbVideoLogSink {
    /// Creates the renderer and seeds it the way `_GBVLPLoadState` does:
    /// `GBVideoReset`, `GBVideoDeserialize`, `GBIODeserialize` and, for SGB models,
    /// `GBSGBDeserialize`.
    fn new(initial: &[u8], sgb_borders: bool) -> Result<Self, String> {
        // `_GBVLPLoadState` does not validate the savestate; it casts the buffer and reads the
        // fields the video unit and I/O page own. Version 1 recordings are shorter than the
        // current struct (0xC400), so the missing tail stays zero.
        let state = if initial.is_empty() {
            None
        } else {
            if initial.len() > GB_STATE_SIZE {
                return Err(format!(
                    "invalid Game Boy video log initial state: {} bytes, expected at most {GB_STATE_SIZE}",
                    initial.len()
                ));
            }
            let mut state = GbSavestate::new();
            state.as_bytes_mut()[..initial.len()].copy_from_slice(initial);
            Some(state)
        };
        let model = state
            .as_ref()
            .map_or(gb_sw::GbModel::DMG, |state| gb_sw::GbModel(state.model()));

        // `GBVideoReset`: the SGB RAMs start at the default border, then the savestate's
        // copies replace them.
        let mut memory = gb_sw::OwnedMemory::new();
        if model.is_sgb() {
            let mut sgb = SgbMemory::default();
            sgb.reset();
            if let Some(char_ram) = sgb.char_ram.as_deref() {
                memory.sgb_char_ram.copy_from_slice(char_ram);
            }
            if let Some(map_ram) = sgb.map_ram.as_deref() {
                memory.sgb_map_ram.copy_from_slice(map_ram);
            }
            if let Some(pal_ram) = sgb.pal_ram.as_deref() {
                memory.sgb_pal_ram.copy_from_slice(pal_ram);
            }
            if let Some(attribute_files) = sgb.attribute_files.as_deref() {
                memory.sgb_attribute_files.copy_from_slice(attribute_files);
            }
            if let Some(attributes) = sgb.attributes.as_deref() {
                memory.sgb_attributes.copy_from_slice(attributes);
            }
        }

        if let Some(state) = &state {
            memory.vram.copy_from_slice(state.segment(GbSegment::Vram));
            memory.oam.copy_from_slice(state.segment(GbSegment::Oam));
            if model.is_sgb() {
                memory.sgb_char_ram.copy_from_slice(state.sgb_char_ram());
                memory.sgb_map_ram.copy_from_slice(state.sgb_map_ram());
                memory.sgb_pal_ram.copy_from_slice(state.sgb_pal_ram());
                memory
                    .sgb_attribute_files
                    .copy_from_slice(state.sgb_atf_ram());
                memory.sgb_attributes[..state.sgb_attributes().len()]
                    .copy_from_slice(&state.sgb_attributes());
            }
        }

        let mut renderer = gb_sw::Renderer::new(model, sgb_borders, memory);
        if let Some(state) = &state {
            // `GBVideoDeserialize`: the renderer is fresh, so the saved palette is replayed
            // into it entry by entry.
            for (index, color) in state.video_palette().iter().enumerate() {
                renderer.write_palette(index as i32, *color);
            }

            // `GBIODeserialize`: every state always replays the position registers.
            for register in [
                gb_sw::reg::GB_REG_LCDC,
                gb_sw::reg::GB_REG_SCY,
                gb_sw::reg::GB_REG_SCX,
                gb_sw::reg::GB_REG_WY,
                gb_sw::reg::GB_REG_WX,
            ] {
                renderer.write_video_register(register, state.io(register as usize));
            }
            // The C check is exact (`gb->model == GB_MODEL_SGB`), so SGB2 skips these too.
            if model == gb_sw::GbModel::SGB {
                for register in [
                    gb_sw::reg::GB_REG_BGP,
                    gb_sw::reg::GB_REG_OBP0,
                    gb_sw::reg::GB_REG_OBP1,
                ] {
                    renderer.write_video_register(register, state.io(register as usize));
                }
            }

            if model.is_sgb() {
                // `GBSGBDeserialize`: render mode, packet buffer, then the ATRC_EN command
                // `GBVideoWriteSGBPacket` is fed at the end of the restore.
                renderer.sgb_render_mode = i32::from(state.sgb_flags().render_mode());
                let mut packet = state.sgb_packet();
                packet[0] = (gb_sw::sgb::ATRC_EN << 3) | 1;
                packet[1] = 0;
                renderer.write_sgb_packet(&packet);
            }
        }

        Ok(Self {
            renderer,
            framed: false,
        })
    }
}

impl PacketSink for GbVideoLogSink {
    fn parse_packet(&mut self, packet: &feature_video_log::DirtyInfo, logger: &mut Logger) -> bool {
        match packet.kind {
            DirtyType::Register => {
                self.renderer
                    .write_video_register(packet.address as u16, packet.value as u8);
            }
            DirtyType::Palette => {
                if packet.address < GB_PALETTE_ENTRIES {
                    self.renderer
                        .write_palette(packet.address as i32, packet.value as u16);
                }
            }
            DirtyType::Oam => {
                let address = packet.address as usize;
                if address < GB_OAM_BUFFER {
                    self.renderer.memory_mut().oam[address] = packet.value as u8;
                    self.renderer.write_oam(packet.address as u16);
                }
            }
            DirtyType::Vram => {
                let address = packet.address as usize;
                if address <= GB_VRAM_SIZE - GB_VRAM_BLOCK {
                    let _ = logger.read_data(
                        &mut self.renderer.memory_mut().vram[address..address + GB_VRAM_BLOCK],
                        true,
                    );
                    self.renderer.write_vram(packet.address as u16);
                }
            }
            DirtyType::Scanline => {
                if (packet.address as usize) < gb_sw::GB_VIDEO_VERTICAL_PIXELS {
                    self.renderer.finish_scanline(packet.address as i32);
                }
            }
            DirtyType::Range => {
                if packet.value < packet.value2
                    && packet.value2 <= gb_sw::GB_VIDEO_HORIZONTAL_PIXELS as u32
                    && (packet.address as usize) < gb_sw::GB_VIDEO_VERTICAL_PIXELS
                {
                    self.renderer.draw_range(
                        packet.value as i32,
                        packet.value2 as i32,
                        packet.address as i32,
                    );
                }
            }
            DirtyType::Frame => {
                self.renderer.finish_frame();
                self.framed = true;
            }
            DirtyType::Buffer => {
                // `BUFFER_OAM` carries a legacy OAM copy, `BUFFER_SGB` one 16-byte SGB
                // packet. The proxy passes the latter straight to the backend.
                match packet.address {
                    1 => {
                        if packet.value2 as usize > GB_OAM_BUFFER {
                            return false;
                        }
                        let _ = logger.discard_data(packet.value2 as usize, true);
                    }
                    2 => {
                        let mut chunk = [0u8; 16];
                        let _ = logger.read_data(&mut chunk, true);
                        if self.renderer.model().is_sgb() {
                            let mut data = [0u8; 128];
                            data[..16].copy_from_slice(&chunk);
                            self.renderer.write_sgb_packet(&data);
                        }
                    }
                    _ => {}
                }
            }
            // The GB proxy stops at a flush; a dummy packet ends the stream.
            DirtyType::Flush | DirtyType::Dummy => return false,
        }
        true
    }
}

/// The `GBVideoLogPlayerCreate` state the cinema runner drives.
pub(crate) struct GbVideoLogCinema {
    logger: Logger,
    sink: GbVideoLogSink,
    frames: u32,
}

impl GbVideoLogCinema {
    /// Opens `data` as a Game Boy video log and prepares the renderer from its initial state.
    ///
    /// `sgb_borders` mirrors `sgb.borders`; the core defaults it to enabled, and the config
    /// value is applied before `_GBVLPLoadState` initialises the renderer.
    pub(crate) fn new(data: &[u8], sgb_borders: bool) -> Result<Self, String> {
        let mut context = LogContext::create(None);
        if !context.load(Box::new(MemoryFile::from_bytes(data))) {
            return Err("cannot load video log".to_owned());
        }
        if context.n_channels() == 0 {
            return Err("video log has no channels".to_owned());
        }

        let mut logger = Logger::renderer_create(true);
        logger.set_memory_sizes(GB_VRAM_SIZE, GB_OAM_SIZE as usize, 0);
        logger.renderer_init();
        if !logger.attach(&context, 0) {
            return Err("cannot attach the video log channel".to_owned());
        }

        let sink = GbVideoLogSink::new(&context.initial_state(), sgb_borders)?;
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

    /// The visible frame size, in pixels: `_GBCoreCurrentVideoSize`.
    pub(crate) fn frame_size(&self) -> (usize, usize) {
        if self.sink.renderer.model().is_sgb() && self.sink.renderer.sgb_borders() {
            (
                gb_sw::SGB_VIDEO_HORIZONTAL_PIXELS,
                gb_sw::SGB_VIDEO_VERTICAL_PIXELS,
            )
        } else {
            (
                gb_sw::GB_VIDEO_HORIZONTAL_PIXELS,
                gb_sw::GB_VIDEO_VERTICAL_PIXELS,
            )
        }
    }

    /// The visible frame, tightly packed at [`Self::frame_size`].
    pub(crate) fn capture(&self) -> Vec<u32> {
        let (pixels, stride) = self.sink.renderer.get_pixels();
        let (width, height) = self.frame_size();
        let mut frame = vec![0; width * height];
        for y in 0..height {
            let source = &pixels[y * stride..y * stride + width];
            frame[y * width..(y + 1) * width].copy_from_slice(source);
        }
        frame
    }
}
