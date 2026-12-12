//! Game Boy Advance machine wiring: the ported board, the ARM executor and the software sink.
//!
//! The executor and bus bridge are the same seam implementations `mgba-pure` uses: the board's
//! [`gba_core::CpuExecutor`] drives [`arm_isa::Cpu`] over [`gba_core::BusMemory`], and the video
//! unit's [`gba_core::VideoSink`] feeds [`gba_software_renderer::Renderer`]. This crate only adds
//! the session wrapper the GUI and the Lua host drive.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use arm_core::{
    ARM_PC, AccessSource as ArmAccessSource, Arm, CpuState, ExecutionMode as CpuMode,
    InterruptHandler, LsmDirection as ArmLsmDirection, PrivilegeMode, Psr,
};
use arm_isa::{ArmMemory, Cpu};
use feature_video_log::Logger;
use gba_battlechip::{BattlechipGate, Flavor};
use gba_bios::{Bios, ExecutionMode as BiosMode, Gba as BiosGba};
use gba_core::{CoreOptions, GbaCore, GbaSystem, VecFile, VideoMemory, VideoSink};
use gba_memory::{LsmDirection as MemoryLsmDirection, MemoryHost as _};
use gba_software_renderer::{Renderer, RendererHost};
use gba_video::{VideoHost as _, VideoRenderer as _};
use sio_drivers::gba_gbp;

use crate::audio::Sample;
use crate::gba_gl::{GlVideo, Sink as GlSink};
use crate::peripherals::{DolphinLink, DolphinStatus, GbpKeyCallback, GbpLink, GbpStatus};
use crate::sensors::{SensorState, SolarSensor, TiltSource};

/// `REG_IE >> 1`.
const REG_IE: usize = 0x200 >> 1;
/// `REG_IF >> 1`.
const REG_IF: usize = 0x202 >> 1;
/// `REG_IME >> 1`.
const REG_IME: usize = 0x208 >> 1;

/// Guard against a machine that never reaches an event (a ROM spinning with the scheduler
/// stopped). A frame's worth of instructions is far below this.
const MAX_STEPS_PER_RUN_LOOP: u32 = 1 << 20;

/// The video memory the board hands a [`VideoSink`], as the rasterizer's host seam.
struct VideoMemoryHost<'a, 'b> {
    memory: &'a VideoMemory<'b>,
}

impl RendererHost for VideoMemoryHost<'_, '_> {
    fn vram(&self) -> &[u8] {
        self.memory.vram
    }

    fn palette(&self) -> &[u16] {
        self.memory.palette
    }

    fn oam(&self) -> &[u16] {
        self.memory.oam
    }
}

/// The ported rasterizer, driven by the video unit's scanline callbacks.
///
/// The renderer is shared (`Rc<RefCell<_>>`) so the runner can read the finished framebuffer
/// after the frame loop; [`RendererHost`] needs the palette and OAM as halfwords, which is what
/// [`gba_core::VideoMemory`] exposes.
struct SoftwareSink {
    renderer: Rc<RefCell<Renderer>>,
}

impl VideoSink for SoftwareSink {
    fn reset(&mut self, memory: &VideoMemory<'_>) {
        let host = VideoMemoryHost { memory };
        self.renderer.borrow_mut().reset(&host);
    }

    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        self.renderer
            .borrow_mut()
            .write_video_register(u32::from(address), value)
    }

    fn draw_scanline(&mut self, memory: &VideoMemory<'_>, y: i32) {
        let host = VideoMemoryHost { memory };
        self.renderer.borrow_mut().draw_scanline(&host, y);
    }

    fn finish_frame(&mut self) {
        self.renderer.borrow_mut().finish_frame();
    }

    fn write_vram(&mut self, address: u32) {
        self.renderer.borrow_mut().write_vram(address);
    }

    fn write_palette(&mut self, address: u32, value: u16) {
        self.renderer.borrow_mut().write_palette(address, value);
    }

    fn write_oam(&mut self, index: u32) {
        self.renderer.borrow_mut().write_oam(index);
    }

    fn set_layer_offset(&mut self, id: usize, x: i32, y: i32) {
        self.renderer.borrow_mut().set_layer_offset(id, x, y);
    }
}

/// A proxy sink that records every video operation into a [`Logger`] and forwards it to the
/// visible sink.
///
/// The video unit reports OAM writes by index only, so the proxy compares the OAM mirror on
/// each scanline and emits the changed halfwords before the scanline packet. Playback therefore
/// applies exactly the OAM state the frame was drawn with.
struct LoggingSink {
    inner: Box<dyn VideoSink>,
    logger: Rc<RefCell<Logger>>,
    oam_mirror: Vec<u16>,
}

impl LoggingSink {
    fn flush_oam(&mut self, memory: &VideoMemory<'_>) {
        if self.oam_mirror.len() != memory.oam.len() {
            self.oam_mirror = memory.oam.to_vec();
            return;
        }
        let mut logger = self.logger.borrow_mut();
        for (index, (&current, previous)) in memory.oam.iter().zip(&self.oam_mirror).enumerate() {
            if current != *previous {
                logger.write_oam(index as u32, current);
            }
        }
        self.oam_mirror.copy_from_slice(memory.oam);
    }
}

impl VideoSink for LoggingSink {
    fn reset(&mut self, memory: &VideoMemory<'_>) {
        self.inner.reset(memory);
        self.oam_mirror.clear();
        self.oam_mirror.extend_from_slice(memory.oam);
        self.logger.borrow_mut().renderer_reset();
    }

    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        let value = self.inner.write_video_register(address, value);
        self.logger
            .borrow_mut()
            .write_video_register(u32::from(address), value);
        value
    }

    fn draw_scanline(&mut self, memory: &VideoMemory<'_>, y: i32) {
        self.flush_oam(memory);
        self.logger.borrow_mut().draw_scanline(memory.vram, y);
        self.inner.draw_scanline(memory, y);
    }

    fn finish_frame(&mut self) {
        {
            let mut logger = self.logger.borrow_mut();
            logger.finish_frame();
            logger.flush();
        }
        self.inner.finish_frame();
    }

    fn write_vram(&mut self, address: u32) {
        self.inner.write_vram(address);
        self.logger.borrow_mut().write_vram(address);
    }

    fn write_palette(&mut self, address: u32, value: u16) {
        self.inner.write_palette(address, value);
        self.logger.borrow_mut().write_palette(address, value);
    }

    fn write_oam(&mut self, index: u32) {
        self.inner.write_oam(index);
    }

    fn set_layer_offset(&mut self, id: usize, x: i32, y: i32) {
        self.inner.set_layer_offset(id, x, y);
    }
}

pub fn is_gba_rom(bytes: &[u8]) -> bool {
    if bytes.len() < 0xC0 || bytes[3] != 0xEA {
        return false;
    }
    // `GBAIsROM`: the fixed 0x96 at 0xB2, or an all-zero header area (homebrew).
    if bytes[0xB2] != 0x96 && bytes[4..0xA0].iter().any(|&byte| byte != 0) {
        return false;
    }
    // `GBAIsBIOS`.
    !(bytes.len() >= 28
        && (0..7).all(|vector| bytes[4 * vector + 3] == 0xEA && bytes[4 * vector + 2] == 0))
}

/// A running GBA: the board plus the rasterizer the video unit draws into.
pub struct GbaSession {
    pub(crate) core: GbaCore,
    renderer: Rc<RefCell<Renderer>>,
    /// The installed OpenGL sink, when `Video > Renderer > OpenGL` is active.
    gl: Option<Rc<RefCell<GlVideo>>>,
    /// The audio frames produced by the most recent [`GbaSession::run_frame`].
    samples: Vec<Sample>,
    dolphin: Option<DolphinLink>,
    gbp: Option<GbpLink>,
    /// The solar sensor level shared with the installed luminance source.
    solar_level: Rc<Cell<u8>>,
    /// The tilt/gyro values shared with the installed rotation source.
    sensor_state: Rc<RefCell<SensorState>>,
    /// The logging proxy installed by a `.mvl` recording.
    video_logger: Option<Rc<RefCell<Logger>>>,
    /// The BattleChip Gate driver and its configuration.
    battlechip: Option<(Flavor, u16)>,
    /// Last applied layer offsets indexed by the `GBA_LAYER_*` ids.
    layer_offsets: [(i32, i32); 7],
}

/// The BattleChip Gate driver status.
pub type BattlechipStatus = (Flavor, u16);

impl GbaSession {
    /// Creates the board, installs the software sink and the ARM executor, then resets.
    ///
    /// `bios`, when present, is loaded before the machine resets so the ARM core starts from
    /// the real boot ROM instead of the HLE/skip path.
    pub fn new(rom: Vec<u8>, bios: Option<&[u8]>) -> Result<Self, String> {
        Self::create(Some(rom), bios)
    }

    /// Boots a GBA BIOS with no cartridge (`File > Boot BIOS`).
    ///
    /// The machine starts from vector 0 with `skip_bios` off; the BIOS keeps running the boot
    /// animation and its no-cartridge path until the user resets or loads a ROM.
    pub fn new_bios_only(bios: &[u8]) -> Result<Self, String> {
        Self::create(None, Some(bios))
    }

    fn create(rom: Option<Vec<u8>>, bios: Option<&[u8]>) -> Result<Self, String> {
        let mut core = GbaCore::new();
        core.set_options(CoreOptions {
            skip_bios: bios.is_none(),
            ..CoreOptions::default()
        });
        if !core.init() {
            return Err("GBA core initialisation failed".to_owned());
        }
        if let Some(bios) = bios
            && !core.load_bios(&mut VecFile::new(bios.to_vec()), 0)
        {
            return Err(
                "the GBA core rejected the BIOS image (expected a 16 KiB boot ROM)".to_owned(),
            );
        }
        if let Some(rom) = rom
            && !core.load_rom(&mut VecFile::new(rom))
        {
            return Err("failed to load the GBA ROM".to_owned());
        }

        let renderer = Rc::new(RefCell::new(Renderer::new()));
        {
            let system = core
                .system_mut()
                .ok_or_else(|| "GBA core has no machine to install the renderer on".to_owned())?;
            let host = system.host_mut();
            let mut units = host.units.borrow_mut();
            let video = units
                .video
                .as_mut()
                .ok_or_else(|| "GBA machine has no video unit".to_owned())?;
            video.renderer_mut().set_sink(Box::new(SoftwareSink {
                renderer: Rc::clone(&renderer),
            }));
        }

        core.reset();

        {
            let system = core
                .system_mut()
                .ok_or_else(|| "GBA core has no machine after reset".to_owned())?;
            let executor = GbaExecutor::new(system, Rc::new(Cell::new(0)));
            system.set_executor(Box::new(executor));
        }

        let solar_level = Rc::new(Cell::new(0));
        let sensor_state = Rc::new(RefCell::new(SensorState::default()));
        if let Some(system) = core.system_mut() {
            system.set_luminance_source(Some(Box::new(SolarSensor::new(Rc::clone(&solar_level)))));
            system.set_rotation_source(Some(Box::new(TiltSource::new(Rc::clone(&sensor_state)))));
        }

        Ok(Self {
            core,
            renderer,
            gl: None,
            samples: Vec::new(),
            dolphin: None,
            gbp: None,
            solar_level,
            sensor_state,
            video_logger: None,
            battlechip: None,
            layer_offsets: [(0, 0); 7],
        })
    }

    /// Sets the solar sensor level (`0..=10`).
    pub fn set_solar_level(&mut self, level: u8) {
        self.solar_level.set(level.min(10));
    }

    /// The configured solar sensor level.
    #[must_use]
    pub fn solar_level(&self) -> u8 {
        self.solar_level.get()
    }

    /// Samples the cartridge's solar sensor, as the GPIO handler does.
    #[must_use]
    pub fn luminance(&mut self) -> Option<u8> {
        self.core.system_mut().map(|system| system.luminance())
    }

    /// Replaces the tilt/gyroscope values forwarded by the rotation source.
    pub fn set_sensor_state(&mut self, state: SensorState) {
        *self.sensor_state.borrow_mut() = state;
    }

    /// The current tilt/gyroscope values.
    #[must_use]
    pub fn sensor_state(&self) -> SensorState {
        *self.sensor_state.borrow()
    }

    /// `_GBACoreAdjustVideoLayer`: moves a `GBA_LAYER_*` layer by `(x, y)`.
    pub fn set_video_layer_offset(&mut self, id: usize, x: i32, y: i32) {
        if id >= self.layer_offsets.len() {
            return;
        }
        self.layer_offsets[id] = (x, y);
        self.core.adjust_video_layer(id, x, y);
    }

    /// `GBA_LAYER_OBJ`: moves every sprite by `(x, y)`.
    pub fn set_obj_offset(&mut self, x: i32, y: i32) {
        self.set_video_layer_offset(4, x, y);
    }

    /// `GBA_LAYER_WIN0 + index`: moves one hardware window by `(x, y)`.
    pub fn set_window_offset(&mut self, index: usize, x: i32, y: i32) {
        if index < 2 {
            self.set_video_layer_offset(5 + index, x, y);
        }
    }

    /// The last applied offset for a layer id.
    #[must_use]
    pub fn layer_offset(&self, id: usize) -> (i32, i32) {
        self.layer_offsets.get(id).copied().unwrap_or((0, 0))
    }

    /// Clears every layer offset.
    pub fn reset_layer_offsets(&mut self) {
        for id in 0..self.layer_offsets.len() {
            self.set_video_layer_offset(id, 0, 0);
        }
    }

    /// Installs the BattleChip Gate on the serial unit.
    ///
    /// Dolphin and the Game Boy Player are detached first; an attached link session keeps the
    /// serial unit and the attach fails with a message the dialog shows.
    pub fn attach_battlechip(&mut self, gate: BattlechipGate) -> Result<(), String> {
        let flavor = gate.flavor();
        let chip_id = gate.chip_id();
        self.detach_dolphin();
        self.detach_gbp();
        self.detach_battlechip();
        let Some(system) = self.core.system_mut() else {
            return Err("the GBA core has no machine".to_owned());
        };
        if system.sio_driver_attached() {
            return Err("stop the link session before attaching the BattleChip Gate".to_owned());
        }
        if !system.attach_sio_driver(gate.into_driver()) {
            return Err("the serial unit rejected the BattleChip Gate driver".to_owned());
        }
        self.battlechip = Some((flavor, chip_id));
        Ok(())
    }

    /// Removes the BattleChip Gate driver.
    pub fn detach_battlechip(&mut self) {
        if self.battlechip.take().is_none() {
            return;
        }
        if let Some(system) = self.core.system_mut() {
            system.detach_sio_driver();
        }
    }

    /// The attached BattleChip Gate's flavor and chip ID.
    #[must_use]
    pub fn battlechip_status(&self) -> Option<BattlechipStatus> {
        self.battlechip
    }

    /// Installs a `.mvl` logging proxy over the active sink.
    pub fn install_video_log(&mut self, logger: Rc<RefCell<Logger>>) -> bool {
        if self.video_logger.is_some() {
            return false;
        }
        self.video_logger = Some(logger);
        let sink = self.wrap_logging(self.current_sink());
        if self.install_sink(sink).is_ok() {
            true
        } else {
            self.video_logger = None;
            false
        }
    }

    /// Removes the `.mvl` logging proxy and restores the plain sink.
    pub fn remove_video_log(&mut self) {
        if self.video_logger.take().is_none() {
            return;
        }
        let sink = self.current_sink();
        let _ = self.install_sink(sink);
    }

    /// The sink matching the renderer selection, without the logging proxy.
    fn current_sink(&self) -> Box<dyn VideoSink> {
        if let Some(gl) = self.gl.as_ref() {
            Box::new(GlSink {
                state: Rc::clone(gl),
            })
        } else {
            Box::new(SoftwareSink {
                renderer: Rc::clone(&self.renderer),
            })
        }
    }

    fn wrap_logging(&self, inner: Box<dyn VideoSink>) -> Box<dyn VideoSink> {
        match self.video_logger.as_ref() {
            Some(logger) => Box::new(LoggingSink {
                inner,
                logger: Rc::clone(logger),
                oam_mirror: Vec::new(),
            }),
            None => inner,
        }
    }

    /// Advances one frame and hands its audio to [`GbaSession::audio_samples`].
    pub fn run_frame(&mut self) {
        self.core.run_frame();
        self.update_gbp();
        self.drain_audio();
    }

    /// Moves the audio produced since the last drain into [`GbaSession::audio_samples`].
    ///
    /// The debugger steps instructions without running a whole frame, so it drains the audio
    /// buffer itself; without that the buffer would grow unbounded while stepping.
    pub fn drain_audio(&mut self) {
        self.samples.clear();
        if let Some(system) = self.core.system_mut() {
            self.samples.extend(
                system
                    .host_mut()
                    .audio_buffer
                    .drain(..)
                    .map(|sample| Sample::new(sample.left, sample.right)),
            );
        }
    }

    /// The audio frames produced by the last [`GbaSession::run_frame`].
    #[must_use]
    pub fn audio_samples(&self) -> &[Sample] {
        &self.samples
    }

    /// `_GBACoreAudioSampleRate`: the GBA audio unit's native rate.
    #[must_use]
    pub fn audio_sample_rate(&self) -> u32 {
        self.core.audio_sample_rate()
    }

    /// The cartridge's save medium, sized by its detected save hardware.
    pub fn save_media(&mut self) -> Option<Vec<u8>> {
        self.core.savedata_clone()
    }

    /// Loads a `.sav` file as the cartridge's save medium.
    pub fn load_save_media(&mut self, data: &[u8]) -> bool {
        let mut file = VecFile::new(data.to_vec());
        self.core.load_save(&mut file)
    }

    /// Makes sure the cartridge exposes a 32 KiB save medium, for cartridges that never touch
    /// their save hardware.
    pub fn ensure_save_media(&mut self) -> bool {
        if self.core.savedata_clone().is_some() {
            return true;
        }
        self.core.savedata_restore(&[0xFF; 0x8000], false)
    }

    /// Resets the machine, keeping the ROM and the installed executor.
    pub fn reset(&mut self) {
        self.core.reset();
        self.layer_offsets = [(0, 0); 7];
        let keys = self.keys();
        if let Some(link) = self.gbp.clone()
            && let Some(system) = self.core.system_mut()
        {
            let devices = system.host().cart_hw.devices | gba_cart_hardware::HW_GB_PLAYER;
            system.host_mut().cart_hw.devices = devices;
            link.set_machine(devices, keys);
        }
    }

    /// Attaches a Dolphin TCP client on the serial unit.
    ///
    /// The driver connects immediately; a server that is not listening is not an error, the
    /// link stays attached with its status reporting the failure so the dialog can retry.
    pub fn attach_dolphin(
        &mut self,
        host: &str,
        data_port: u16,
        clock_port: u16,
    ) -> Result<(), String> {
        self.detach_gbp();
        self.detach_dolphin();
        self.detach_battlechip();
        let Some(system) = self.core.system_mut() else {
            return Err("the GBA core has no machine".to_owned());
        };
        if system.sio_driver_attached() {
            return Err("stop the link session before connecting Dolphin".to_owned());
        }
        let link = DolphinLink::new(if host.is_empty() {
            crate::peripherals::DOLPHIN_HOST
        } else {
            host
        });
        let mut driver = link.driver();
        let _ = driver.connect(data_port, clock_port);
        system.set_serial_host(Some(link.transport()));
        if !system.attach_sio_driver(Box::new(driver)) {
            system.set_serial_host(None);
            return Err("the serial unit rejected the Dolphin driver".to_owned());
        }
        self.dolphin = Some(link);
        Ok(())
    }

    /// Removes the Dolphin driver and its sockets.
    pub fn detach_dolphin(&mut self) {
        if self.dolphin.take().is_none() {
            return;
        }
        if let Some(system) = self.core.system_mut() {
            system.set_serial_host(None);
            system.detach_sio_driver();
        }
    }

    /// The Dolphin link state, when one is attached.
    #[must_use]
    pub fn dolphin_status(&self) -> Option<DolphinStatus> {
        self.dolphin.as_ref().map(DolphinLink::status)
    }

    /// Attaches the Game Boy Player driver and its key callback.
    pub fn attach_gbp(&mut self) -> Result<(), String> {
        self.detach_dolphin();
        self.detach_gbp();
        self.detach_battlechip();
        let pad = self.keys();
        let link = GbpLink::new();
        let Some(system) = self.core.system_mut() else {
            return Err("the GBA core has no machine".to_owned());
        };
        if system.sio_driver_attached() {
            return Err("stop the link session before attaching the Game Boy Player".to_owned());
        }
        let devices = system.host().cart_hw.devices | gba_cart_hardware::HW_GB_PLAYER;
        link.set_machine(devices, pad);
        system.host_mut().cart_hw.devices = devices;
        system.set_serial_host(Some(link.transport()));
        if !system.attach_sio_driver(Box::new(link.driver())) {
            system.set_serial_host(None);
            return Err("the serial unit rejected the Game Boy Player driver".to_owned());
        }
        link.set_attached(true);
        self.core
            .set_key_callback(Some(Box::new(GbpKeyCallback::new(&link))));
        self.gbp = Some(link);
        Ok(())
    }

    /// Removes the Game Boy Player driver and its key callback.
    pub fn detach_gbp(&mut self) {
        if self.gbp.take().is_none() {
            return;
        }
        self.core.set_key_callback(None);
        if let Some(system) = self.core.system_mut() {
            system.set_serial_host(None);
            system.detach_sio_driver();
        }
    }

    /// The Game Boy Player state, when one is attached.
    #[must_use]
    pub fn gbp_status(&self) -> Option<GbpStatus> {
        self.gbp.as_ref().map(GbpLink::status)
    }

    /// Runs `GBASIOPlayerUpdate` for an attached Game Boy Player.
    fn update_gbp(&mut self) {
        let Some(link) = self.gbp.clone() else {
            return;
        };
        let (screen, devices) = {
            let Some(system) = self.core.system() else {
                return;
            };
            (
                gba_gbp::check_screen_bytes(&system.host().pram, &system.host().vram),
                system.host().cart_hw.devices,
            )
        };
        let pad = self.keys();
        link.set_machine(devices, pad);
        let update = link.update(screen, pad);
        if let Some(devices) = update.devices
            && let Some(system) = self.core.system_mut()
        {
            system.host_mut().cart_hw.devices = devices;
        }
        if update.install_callback {
            self.core
                .set_key_callback(Some(Box::new(GbpKeyCallback::new(&link))));
        }
        if update.restore_callback {
            self.core.set_key_callback(None);
        }
        if update.attach_driver {
            self.attach_gbp_driver(&link);
        }
    }

    /// Attaches the player driver after the boot-screen detection requested it.
    fn attach_gbp_driver(&mut self, link: &GbpLink) {
        let attached = {
            let Some(system) = self.core.system_mut() else {
                return;
            };
            if system.sio_driver_attached() {
                false
            } else {
                system.set_serial_host(Some(link.transport()));
                if system.attach_sio_driver(Box::new(link.driver())) {
                    true
                } else {
                    system.set_serial_host(None);
                    false
                }
            }
        };
        if attached {
            link.set_attached(true);
            self.core
                .set_key_callback(Some(Box::new(GbpKeyCallback::new(link))));
        }
    }

    /// Sets the emulated key bitfield.
    pub fn set_keys(&mut self, keys: u32) {
        self.core.set_keys(keys);
        if let Some(link) = &self.gbp {
            link.set_pad(keys);
        }
    }

    /// The current key bitfield.
    #[must_use]
    pub fn keys(&self) -> u32 {
        self.core.keys()
    }

    /// Frames executed since reset.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.core.frame_counter()
    }

    /// Native video size.
    #[must_use]
    pub const fn screen_size(&self) -> (usize, usize) {
        (
            gba_core::GBA_VIDEO_HORIZONTAL_PIXELS as usize,
            gba_core::GBA_VIDEO_VERTICAL_PIXELS as usize,
        )
    }

    /// Serialises the machine.
    pub fn save_state(&mut self) -> Vec<u8> {
        self.core.save_state()
    }

    /// Restores a state and replays the display registers into the rasterizer.
    pub fn load_state(&mut self, state: &[u8]) -> bool {
        gba_restore_state(&mut self.core, state).is_ok()
    }

    /// Whether the OpenGL sink is installed on the machine.
    #[must_use]
    pub fn gl_active(&self) -> bool {
        self.gl.is_some()
    }

    /// The driver's `GL_VERSION` string while OpenGL is active.
    #[must_use]
    pub fn gl_version(&self) -> Option<String> {
        self.gl.as_ref().map(|gl| gl.borrow().version().to_owned())
    }

    /// The last GL readback error, once.
    pub fn take_gl_error(&self) -> Option<String> {
        self.gl.as_ref().and_then(|gl| gl.borrow_mut().take_error())
    }

    /// `Video > Renderer > OpenGL`: installs the ported GL renderer as the machine's sink.
    ///
    /// `gl` must be the same eframe context that is current on this thread. The current video
    /// memory mirror seeds the renderer, and the video unit's latched registers are replayed
    /// the way `GBAVideoAssociateRenderer` does, so a mid-game switch draws the next frame with
    /// the running game's state. Returns the driver's `GL_VERSION`.
    ///
    /// # Errors
    ///
    /// Returns the shader compile/link log or GL object-creation error. Nothing is installed
    /// when this fails; the previous (software) sink keeps running.
    pub fn enable_gl(&mut self, gl: &'static eframe::glow::Context) -> Result<String, String> {
        let state = {
            let system = self
                .core
                .system_mut()
                .ok_or_else(|| "GBA core has no machine to install the renderer on".to_owned())?;
            let host = system.host_mut();
            let mut units = host.units.borrow_mut();
            let video = units
                .video
                .as_mut()
                .ok_or_else(|| "GBA machine has no video unit".to_owned())?;
            GlVideo::new(gl, &video.renderer().memory())?
        };
        let state = Rc::new(RefCell::new(state));
        let version = state.borrow().version().to_owned();
        let sink = self.wrap_logging(Box::new(GlSink {
            state: Rc::clone(&state),
        }));
        self.install_sink(sink)?;
        self.gl = Some(state);
        Ok(version)
    }

    /// `Video > Renderer > Software`: reinstalls the software rasterizer and releases the GL
    /// objects while the context is still current.
    pub fn disable_gl(&mut self) {
        if self.gl.is_none() {
            return;
        }
        let software = self.wrap_logging(Box::new(SoftwareSink {
            renderer: Rc::clone(&self.renderer),
        }));
        if self.install_sink(software).is_ok() {
            // Dropping the last `Rc` here runs `GlRenderer::deinit` on the current context.
            self.gl = None;
        }
    }

    /// Installs `sink`, resets it with the current memory mirror and replays the display
    /// registers (`GBAVideoAssociateRenderer`).
    fn install_sink(&mut self, sink: Box<dyn VideoSink>) -> Result<(), String> {
        let system = self
            .core
            .system_mut()
            .ok_or_else(|| "GBA core has no machine to install the renderer on".to_owned())?;
        let host = system.host_mut();
        let mut units = host.units.borrow_mut();
        let video = units
            .video
            .as_mut()
            .ok_or_else(|| "GBA machine has no video unit".to_owned())?;
        let renderer = video.renderer_mut();
        renderer.set_sink(sink);
        renderer.reset();
        renderer.write_video_register(
            gba_video::reg::DISPCNT,
            host.read_io(gba_video::reg::DISPCNT),
        );
        renderer.write_video_register(
            gba_video::reg::STEREOCNT,
            host.read_io(gba_video::reg::STEREOCNT),
        );
        let mut address = gba_video::reg::BG0CNT;
        while address < 0x56 {
            // `video.c` skips the reserved halfword at 0x4E.
            if address != 0x4E {
                renderer.write_video_register(address, host.read_io(address));
            }
            address += 2;
        }
        Ok(())
    }

    /// Calls `f` with the renderer's `(stride, pixels)`.
    pub fn with_pixels<R>(&self, f: impl FnOnce(usize, &[u32]) -> R) -> R {
        if let Some(gl) = self.gl.as_ref() {
            let mut video = gl.borrow_mut();
            let (stride, pixels) = video.pixels();
            return f(stride, pixels);
        }
        let rasterizer = self.renderer.borrow();
        let (stride, pixels) = rasterizer.get_pixels();
        f(stride, pixels)
    }

    /// `GBAVideoSoftwareRendererPutPixels`: restores a captured framebuffer.
    pub fn put_pixels(&mut self, stride: usize, pixels: &[u32]) {
        if let Some(gl) = self.gl.as_ref() {
            gl.borrow_mut().put_pixels(stride, pixels);
            return;
        }
        self.renderer.borrow_mut().put_pixels(stride, pixels);
    }

    /// The game title from the cartridge header.
    #[must_use]
    pub fn title(&self) -> String {
        let info = self.core.game_info();
        header_text(&info.title)
    }

    /// Whether the cartridge override raised `HW_EREADER`, so the scanner's cards reach a
    /// mounted e-Reader.
    #[must_use]
    pub fn has_ereader(&self) -> bool {
        self.core.system().is_some_and(|system| {
            system.host().cart_hw.devices & gba_cart_hardware::HW_EREADER != 0
        })
    }

    /// `GBACartEReaderQueueCard`: hand a raw card image to the next scan.
    ///
    /// Returns `false` when the machine is gone or the e-Reader's 16-entry queue is full.
    pub fn queue_ereader_card(&mut self, data: &[u8]) -> bool {
        self.core
            .system_mut()
            .is_some_and(|system| system.queue_ereader_card(data))
    }
}

/// Decodes a NUL-terminated header field.
fn header_text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| char::from(byte))
        .collect()
}

/// Loads a Game Boy Advance savestate.
///
/// `load_state` restores the video unit before the I/O page, so the video unit schedules its
/// next event from the pre-load VCOUNT/DISPSTAT; replaying the restore (all assignments are
/// idempotent) lets it see the saved registers, which keeps the frame clock aligned.
fn gba_restore_state(core: &mut GbaCore, state: &[u8]) -> Result<(), String> {
    if !core.load_state(state) || !core.load_state(state) {
        return Err(format!("invalid save state ({} bytes)", state.len()));
    }
    // `video.restore` resets the renderer, which clears its latched display registers. Replaying
    // the restored I/O page the way `GBAVideoAssociateRenderer` does puts the rasterizer back in
    // the state the saved frame was drawn with, so a replayed frame draws matching pixels.
    let Some(system) = core.system_mut() else {
        return Err("GBA core has no machine after loading a state".to_owned());
    };
    let host = system.host_mut();
    let mut units = host.units.borrow_mut();
    let Some(video) = units.video.as_mut() else {
        return Err("GBA machine has no video unit".to_owned());
    };
    let renderer = video.renderer_mut();
    renderer.write_video_register(
        gba_video::reg::DISPCNT,
        host.read_io(gba_video::reg::DISPCNT),
    );
    renderer.write_video_register(
        gba_video::reg::STEREOCNT,
        host.read_io(gba_video::reg::STEREOCNT),
    );
    let mut address = gba_video::reg::BG0CNT;
    while address < 0x56 {
        // `video.c` skips the reserved halfword at 0x4E.
        if address != 0x4E {
            renderer.write_video_register(address, host.read_io(address));
        }
        address += 2;
    }
    Ok(())
}

/// `arm-core`'s memory seam over the board.
///
/// The C core receives the machine as `cpu->master`; this struct keeps the same pointer while a
/// CPU step runs. The pointer is installed by [`GbaExecutor`] around the step and cleared
/// afterwards. Every callback forwards to [`gba_core::BusMemory`], which resolves the active
/// region, the ROM geometry, the BIOS prefetch latch and the waitstates against the ported bus,
/// so no access has to be intercepted here.
#[derive(Default)]
struct BoardBridge {
    system: Option<*mut GbaSystem>,
    /// The register mask of an in-flight `loadMultiple`, whose loaded values the bus wrote into
    /// the board's CPU frame (the executing core owns a separate register file).
    pending_load_mask: Option<u32>,
}

/// # Safety
///
/// `ptr` must point at a live `GbaSystem` and no other reference to it may be used while the
/// returned reference is alive. [`GbaExecutor`] installs the machine pointer for the duration of
/// a `CpuExecutor` call and drives the whole call through that pointer.
unsafe fn machine<'a>(ptr: *mut GbaSystem) -> &'a mut GbaSystem {
    unsafe { &mut *ptr }
}

impl BoardBridge {
    fn with_system<R>(&mut self, f: impl FnOnce(&mut GbaSystem) -> R) -> Option<R> {
        let ptr = self.system?;
        Some(f(unsafe { machine(ptr) }))
    }

    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.with_system(|system| system.bus().load32(address, cycles))
            .unwrap_or(0)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.with_system(|system| system.bus().load16(address, cycles))
            .unwrap_or(0)
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.with_system(|system| system.bus().load8(address, cycles))
            .unwrap_or(0)
    }

    fn store32(&mut self, address: u32, value: u32, cycles: Option<&mut i32>) {
        self.with_system(|system| system.bus().store32(address, value, cycles));
    }

    fn store16(&mut self, address: u32, value: u16, cycles: Option<&mut i32>) {
        self.with_system(|system| system.bus().store16(address, value, cycles));
    }

    fn store8(&mut self, address: u32, value: u8, cycles: Option<&mut i32>) {
        self.with_system(|system| system.bus().store8(address, value, cycles));
    }

    fn load_multiple(
        &mut self,
        address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.pending_load_mask = Some(mask as u32 & 0xFFFF);
        self.with_system(|system| system.bus().load_multiple(address, mask, direction, cycles))
            .unwrap_or(0)
    }

    fn store_multiple(
        &mut self,
        address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.with_system(|system| {
            system
                .bus()
                .store_multiple(address, mask, direction, cycles)
        })
        .unwrap_or(0)
    }

    fn active_mask(&self) -> u32 {
        self.system
            .map(|ptr| unsafe { (*ptr).host().active_mask })
            .unwrap_or(0)
    }

    fn active_cycles(&self) -> [u32; 4] {
        self.system
            .map(|ptr| unsafe {
                let host = (*ptr).host();
                [
                    host.active_cycles[0] as u32,
                    host.active_cycles[1] as u32,
                    host.active_cycles[2] as u32,
                    host.active_cycles[3] as u32,
                ]
            })
            .unwrap_or([0; 4])
    }

    fn set_active_region(&mut self, address: u32) {
        self.with_system(|system| {
            let _ = system.bus().set_active_region(address);
        });
    }

    fn load_active32(&mut self, address: u32) -> u32 {
        self.with_system(|system| system.bus().load_active32(address))
            .unwrap_or(0)
    }

    fn load_active16(&mut self, address: u32) -> u32 {
        self.with_system(|system| system.bus().load_active16(address))
            .unwrap_or(0)
    }

    fn set_thumb_mode(&mut self, thumb: bool) {
        self.with_system(|system| system.bus().set_thumb_mode(thumb));
    }

    fn stall(&mut self, wait: i32) -> i32 {
        self.with_system(|system| system.bus().stall(wait))
            .unwrap_or(wait)
    }

    fn access_source(&self) -> ArmAccessSource {
        self.system
            .map(|ptr| {
                let host = unsafe { (*ptr).host() };
                match host.access_source {
                    gba_memory::AccessSource::Unknown => ArmAccessSource::Unknown,
                    gba_memory::AccessSource::Program => ArmAccessSource::Program,
                    gba_memory::AccessSource::Dma => ArmAccessSource::Dma,
                    gba_memory::AccessSource::System => ArmAccessSource::System,
                    gba_memory::AccessSource::Decompress => ArmAccessSource::Decompress,
                    gba_memory::AccessSource::Copy => ArmAccessSource::Copy,
                }
            })
            .unwrap_or(ArmAccessSource::Unknown)
    }

    fn set_access_source(&mut self, source: ArmAccessSource) {
        self.with_system(|system| {
            system.host_mut().access_source = match source {
                ArmAccessSource::Unknown => gba_memory::AccessSource::Unknown,
                ArmAccessSource::Program => gba_memory::AccessSource::Program,
                ArmAccessSource::Dma => gba_memory::AccessSource::Dma,
                ArmAccessSource::System => gba_memory::AccessSource::System,
                ArmAccessSource::Decompress => gba_memory::AccessSource::Decompress,
                ArmAccessSource::Copy => gba_memory::AccessSource::Copy,
            };
        });
    }
}

/// The shared handle the ARM core holds while [`GbaExecutor`] keeps its own copy.
#[derive(Clone)]
struct BusHandle(Rc<RefCell<BoardBridge>>);

impl ArmMemory for BusHandle {
    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.0.borrow_mut().load32(address, cycles)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.0.borrow_mut().load16(address, cycles)
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.0.borrow_mut().load8(address, cycles)
    }

    fn store32(&mut self, address: u32, value: i32, cycles: Option<&mut i32>) {
        self.0.borrow_mut().store32(address, value as u32, cycles);
    }

    fn store16(&mut self, address: u32, value: i16, cycles: Option<&mut i32>) {
        self.0.borrow_mut().store16(address, value as u16, cycles);
    }

    fn store8(&mut self, address: u32, value: i8, cycles: Option<&mut i32>) {
        self.0.borrow_mut().store8(address, value as u8, cycles);
    }

    fn load_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.0
            .borrow_mut()
            .load_multiple(base_address, mask, direction, cycles)
    }

    fn store_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.0
            .borrow_mut()
            .store_multiple(base_address, mask, direction, cycles)
    }

    fn active_mask(&self) -> u32 {
        self.0.borrow().active_mask()
    }

    fn active_seq_cycles32(&self) -> u32 {
        self.0.borrow().active_cycles()[0]
    }

    fn active_seq_cycles16(&self) -> u32 {
        self.0.borrow().active_cycles()[1]
    }

    fn active_nonseq_cycles32(&self) -> u32 {
        self.0.borrow().active_cycles()[2]
    }

    fn active_nonseq_cycles16(&self) -> u32 {
        self.0.borrow().active_cycles()[3]
    }

    fn set_active_region(&mut self, address: u32) {
        self.0.borrow_mut().set_active_region(address);
    }

    fn load_active32(&mut self, address: u32) -> u32 {
        self.0.borrow_mut().load_active32(address)
    }

    fn load_active16(&mut self, address: u32) -> u32 {
        self.0.borrow_mut().load_active16(address)
    }

    fn set_thumb_mode(&mut self, thumb: bool) {
        self.0.borrow_mut().set_thumb_mode(thumb);
    }

    fn stall(&mut self, wait: i32) -> i32 {
        self.0.borrow_mut().stall(wait)
    }

    fn access_source(&self) -> ArmAccessSource {
        self.0.borrow().access_source()
    }

    fn set_access_source(&mut self, source: ArmAccessSource) {
        self.0.borrow_mut().set_access_source(source);
    }
}

/// Deferred work the instruction callbacks cannot do themselves.
#[derive(Default)]
struct Deferred {
    swi: Option<i32>,
    irq_test: bool,
}

struct InterruptTrap {
    deferred: Rc<RefCell<Deferred>>,
}

impl InterruptHandler for InterruptTrap {
    fn swi16(&mut self, _cpu: &mut CpuState, immediate: i32) {
        self.deferred.borrow_mut().swi = Some(immediate);
    }

    fn swi32(&mut self, _cpu: &mut CpuState, immediate: i32) {
        self.deferred.borrow_mut().swi = Some(immediate >> 16);
    }

    fn read_cpsr(&mut self, _cpu: &mut CpuState) {
        self.deferred.borrow_mut().irq_test = true;
    }
}

/// The machine as the HLE BIOS layer sees it, plus the wave RAM byte view the BIOS resets.
struct BiosHost<'a> {
    arm: &'a mut Arm,
    system: &'a mut GbaSystem,
    bus: Rc<RefCell<BoardBridge>>,
    wave: [u8; 32],
}

impl<'a> BiosHost<'a> {
    fn new(arm: &'a mut Arm, system: &'a mut GbaSystem, bus: Rc<RefCell<BoardBridge>>) -> Self {
        let mut wave = [0u8; 32];
        if let Some(audio) = system.host().units.borrow().audio.as_ref() {
            for (index, word) in audio.psg.ch3.wavedata32.iter().enumerate() {
                wave[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
            }
        }
        Self {
            arm,
            system,
            bus,
            wave,
        }
    }

    fn publish_cpu(&mut self) {
        let state = self.arm.state;
        let host = self.system.host_mut();
        host.cpu.state.regs.gprs = state.regs.gprs;
        host.cpu.state.prefetch = state.prefetch;
        host.cpu.state.execution_mode = state.execution_mode;
        host.cpu.state.privilege_mode = state.privilege_mode;
    }
}

impl Drop for BiosHost<'_> {
    fn drop(&mut self) {
        let mut units = self.system.host_mut().units.borrow_mut();
        if let Some(audio) = units.audio.as_mut() {
            for (index, chunk) in self.wave.as_chunks::<4>().0.iter().enumerate() {
                audio.psg.ch3.wavedata32[index] =
                    u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            }
        }
    }
}

impl BiosGba for BiosHost<'_> {
    fn gpr(&self, index: usize) -> u32 {
        self.arm.state.regs.gprs[index] as u32
    }

    fn set_gpr(&mut self, index: usize, value: u32) {
        self.arm.state.regs.gprs[index] = value as i32;
    }

    fn cpsr(&self) -> u32 {
        self.arm.state.regs.cpsr.packed()
    }

    fn set_cpsr(&mut self, value: u32) {
        self.arm.state.regs.cpsr = Psr::from_packed(value);
    }

    fn spsr(&self) -> u32 {
        self.arm.state.regs.spsr.packed()
    }

    fn set_spsr(&mut self, value: u32) {
        self.arm.state.regs.spsr = Psr::from_packed(value);
    }

    fn execution_mode(&self) -> BiosMode {
        match self.arm.state.execution_mode {
            CpuMode::Arm => BiosMode::Arm,
            CpuMode::Thumb => BiosMode::Thumb,
        }
    }

    fn add_cycles(&mut self, cycles: i32) {
        self.arm.state.cycles = self.arm.state.cycles.wrapping_add(cycles);
    }

    fn active_nonseq_cycles16(&self) -> u32 {
        self.system.host().active_cycles[3] as u32
    }

    fn active_nonseq_cycles32(&self) -> u32 {
        self.system.host().active_cycles[2] as u32
    }

    fn active_seq_cycles16(&self) -> u32 {
        self.system.host().active_cycles[1] as u32
    }

    fn active_seq_cycles32(&self) -> u32 {
        self.system.host().active_cycles[0] as u32
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.system.memory_mut().load8(address, cycles)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.system.memory_mut().load16(address, cycles)
    }

    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.system.memory_mut().load32(address, cycles)
    }

    fn store8(&mut self, address: u32, value: u8, cycles: Option<&mut i32>) {
        self.system.memory_mut().store8(address, value, cycles);
    }

    fn store16(&mut self, address: u32, value: u16, cycles: Option<&mut i32>) {
        self.system.memory_mut().store16(address, value, cycles);
    }

    fn store32(&mut self, address: u32, value: u32, cycles: Option<&mut i32>) {
        self.system.memory_mut().store32(address, value, cycles);
    }

    fn access_source(&self) -> gba_bios::AccessSource {
        match self.bus.borrow().access_source() {
            ArmAccessSource::Unknown => gba_bios::AccessSource::Unknown,
            ArmAccessSource::Program => gba_bios::AccessSource::Program,
            ArmAccessSource::Dma => gba_bios::AccessSource::Dma,
            ArmAccessSource::System => gba_bios::AccessSource::System,
            ArmAccessSource::Decompress => gba_bios::AccessSource::Decompress,
            ArmAccessSource::Copy => gba_bios::AccessSource::Copy,
        }
    }

    fn set_access_source(&mut self, source: gba_bios::AccessSource) {
        self.bus.borrow_mut().set_access_source(match source {
            gba_bios::AccessSource::Unknown => ArmAccessSource::Unknown,
            gba_bios::AccessSource::Program => ArmAccessSource::Program,
            gba_bios::AccessSource::Dma => ArmAccessSource::Dma,
            gba_bios::AccessSource::System => ArmAccessSource::System,
            gba_bios::AccessSource::Decompress => ArmAccessSource::Decompress,
            gba_bios::AccessSource::Copy => ArmAccessSource::Copy,
        });
    }

    fn active_region(&self) -> i32 {
        self.system.memory().active_region()
    }

    fn set_active_region(&mut self, region: i32) {
        // `gba->memory.activeRegion` selects the mapped region for the BIOS loaders; the CPU's
        // fetch region is untouched, exactly like the direct C assignment.
        let _ = self.system.select_active_region((region as u32) << 24);
    }

    fn io16(&self, index: usize) -> u16 {
        self.system.host().io.io()[index]
    }

    fn wram(&mut self) -> &mut [u8] {
        self.system.host_mut().wram.as_mut_slice()
    }

    fn iwram(&mut self) -> &mut [u8] {
        self.system.host_mut().iwram.as_mut_slice()
    }

    fn palette(&mut self) -> &mut [u8] {
        self.system.host_mut().pram.as_mut_slice()
    }

    fn vram(&mut self) -> &mut [u8] {
        self.system.host_mut().vram.as_mut_slice()
    }

    fn oam(&mut self) -> &mut [u8] {
        self.system.host_mut().oam.as_mut_slice()
    }

    fn wavedata(&mut self) -> &mut [u8] {
        &mut self.wave
    }

    fn video_reset(&mut self) {
        let mut video = self
            .system
            .host()
            .units
            .borrow_mut()
            .video
            .take()
            .expect("video unit is installed");
        video.renderer_mut().reset();
        self.system.host().units.borrow_mut().video = Some(video);
    }

    fn write_video_register(&mut self, address: u32, value: u16) {
        let mut video = self
            .system
            .host()
            .units
            .borrow_mut()
            .video
            .take()
            .expect("video unit is installed");
        video.write_register(self.system.host_mut(), address as u16, value);
        self.system.host().units.borrow_mut().video = Some(video);
    }

    fn bios_stall(&self) -> u32 {
        self.system.host().bios_stall
    }

    fn set_bios_stall(&mut self, value: u32) {
        self.system.host_mut().bios_stall = value;
    }

    fn set_bios_prefetch(&mut self, value: u32) {
        self.system.memory_mut().set_bios_prefetch(value);
    }

    fn full_bios(&self) -> bool {
        self.system.host().has_bios()
    }

    fn vba_bug_compat(&self) -> bool {
        self.system.host().vba_bug_compat
    }

    fn log(&mut self, _level: gba_bios::LogLevel, _message: std::fmt::Arguments<'_>) {}

    fn raise_swi(&mut self) {
        self.arm.raise_swi();
    }

    fn stop(&mut self) {
        self.system.host_mut().stop();
    }

    fn print_flush(&mut self) {}

    fn set_privilege_mode(&mut self, mode: u8) {
        self.arm.set_privilege_mode(PrivilegeMode(i32::from(mode)));
    }

    fn read_cpsr(&mut self) {
        self.arm.read_cpsr();
    }

    fn write_pc(&mut self) {
        let _ = self.arm.arm_write_pc();
    }

    fn store_multiple_db(&mut self, address: u32, mask: u16) -> u32 {
        self.publish_cpu();
        self.system.memory_mut().store_multiple(
            address,
            u32::from(mask),
            MemoryLsmDirection(3),
            None,
        )
    }
}

/// The `CpuExecutor` the GBA board drives.
struct GbaExecutor {
    cpu: Cpu,
    bus: Rc<RefCell<BoardBridge>>,
    deferred: Rc<RefCell<Deferred>>,
    instructions: Rc<Cell<u64>>,
}

impl GbaExecutor {
    /// Attaches the executing CPU to the freshly reset machine.
    fn new(system: &mut GbaSystem, instructions: Rc<Cell<u64>>) -> Self {
        let bus = Rc::new(RefCell::new(BoardBridge::default()));
        let deferred = Rc::new(RefCell::new(Deferred::default()));
        let cpu = Cpu::new(
            BusHandle(Rc::clone(&bus)),
            InterruptTrap {
                deferred: Rc::clone(&deferred),
            },
        );
        let mut executor = Self {
            cpu,
            bus,
            deferred,
            instructions,
        };
        let ptr = system as *mut GbaSystem;
        executor.install(ptr);
        // The board reset (`ARMReset`, `GBASkipBIOS`) fills the pipeline through the bus; adopt
        // the resulting frame as the executing core's state.
        executor.cpu.core.state = unsafe { (*ptr).host().cpu.state };
        executor.uninstall();
        executor
    }

    fn install(&mut self, system: *mut GbaSystem) {
        self.bus.borrow_mut().system = Some(system);
    }

    fn uninstall(&mut self) {
        self.bus.borrow_mut().system = None;
    }

    fn sync_clock(&mut self, system: *mut GbaSystem) {
        let cycles = self.cpu.core.state.cycles;
        unsafe {
            (*system).host_mut().clock.relative_cycles = cycles;
        }
    }

    /// Copies the live registers the bus inspects into the board's CPU frame.
    fn publish(&mut self, system: *mut GbaSystem) {
        let state = self.cpu.core.state;
        let host = unsafe { (*system).host_mut() };
        host.cpu.state.regs.gprs = state.regs.gprs;
        host.cpu.state.prefetch = state.prefetch;
        host.cpu.state.execution_mode = state.execution_mode;
        host.cpu.state.privilege_mode = state.privilege_mode;
    }

    fn publish_full(&mut self, system: *mut GbaSystem) {
        let state = self.cpu.core.state;
        unsafe {
            (*system).host_mut().cpu.state = state;
        }
    }

    /// Cycles until the earliest scheduled event.
    fn next_event(&mut self, system: *mut GbaSystem) -> i32 {
        let host = unsafe { (*system).host() };
        let now = host.current_time();
        let mut next = host.video_event_until();
        let mut consider = |when: i32| {
            let delta = when.wrapping_sub(now);
            if delta < next {
                next = delta;
            }
        };
        for event in host.audio_events.into_iter().flatten() {
            consider(event);
        }
        for event in [
            host.irq_pending,
            host.dma_event_at,
            host.sio_event_at,
            host.sio_driver_event_at,
            host.dust_at,
        ]
        .into_iter()
        .flatten()
        {
            consider(event);
        }
        if let Some(timers) = host.units.borrow().timers.as_ref() {
            let delta = timers.next_event_time(host);
            if delta < next {
                next = delta;
            }
        }
        next
    }

    fn sleeping(&self, system: *mut GbaSystem) -> bool {
        let host = unsafe { (*system).host() };
        host.halted || host.stopped || host.cpu_blocked || self.cpu.core.state.halted != 0
    }

    fn process_events(&mut self, system: *mut GbaSystem) {
        // `mTimingTick(0)` still drains events that are already due, so never skip the tick.
        let elapsed = self.cpu.core.state.cycles.max(1);
        self.cpu.core.state.cycles = 0;

        let prefetch = self.cpu.core.state.prefetch[1];
        let thumb = self.cpu.core.state.execution_mode == CpuMode::Thumb;
        unsafe {
            let host = (*system).host_mut();
            host.bus = if thumb {
                prefetch | (prefetch << 16)
            } else {
                prefetch
            };
            host.clock.relative_cycles = 0;
            (*system).advance(elapsed);
        }

        let (ime, irq_bits, pending) = unsafe {
            let host = (*system).host();
            (
                host.io.io()[REG_IME] != 0,
                host.io.io()[REG_IE] & host.io.io()[REG_IF],
                host.irq_pending.is_some(),
            )
        };
        if !pending {
            // `_triggerIRQ`: wake the CPU and enter the IRQ vector when armed.
            if irq_bits != 0 {
                unsafe {
                    let host = (*system).host_mut();
                    host.halted = false;
                    host.stopped = false;
                }
                self.cpu.core.state.halted = 0;
            }
            if ime && irq_bits != 0 && !self.cpu.core.state.regs.cpsr.i() {
                // The entry fetch runs against the bus, which latches the live prefetch word
                // when it leaves the BIOS, so hand it the current frame first.
                self.publish(system);
                self.cpu.core.raise_irq();
            }
        }
    }

    fn after_step(&mut self, system: *mut GbaSystem) {
        let swi = {
            let mut deferred = self.deferred.borrow_mut();
            deferred.swi.take()
        };
        if let Some(immediate) = swi {
            self.run_swi(system, immediate);
        }
        let test_irq = {
            let mut deferred = self.deferred.borrow_mut();
            let value = deferred.irq_test;
            deferred.irq_test = false;
            value
        };
        if test_irq {
            self.sync_clock(system);
            unsafe {
                (*system).host_mut().test_irq(0);
            }
        }
        let mask = {
            let mut bus = self.bus.borrow_mut();
            bus.pending_load_mask.take()
        };
        if let Some(mask) = mask {
            self.apply_ldm(system, mask);
        }
        self.publish(system);
    }

    fn run_swi(&mut self, system: *mut GbaSystem, immediate: i32) {
        self.publish_full(system);
        let system = unsafe { machine(system) };
        let bus = Rc::clone(&self.bus);
        let mut host = BiosHost::new(&mut self.cpu.core, system, bus);
        let mut bios = Bios::new();
        bios.swi16(&mut host, immediate);
    }

    /// `GBALoadMultiple` writes the loaded registers into the machine's CPU frame in C; the port's
    /// bus writes them into the board frame instead. Deliver them to the executing core.
    fn apply_ldm(&mut self, system: *mut GbaSystem, mask: u32) {
        let bits = if mask == 0 {
            1u32 << ARM_PC
        } else {
            mask & 0xFFFF
        };
        let loaded = unsafe { (*system).host().cpu.state.regs.gprs };
        for register in 0..16 {
            if bits & (1 << register) != 0 {
                self.cpu.core.state.regs.gprs[register] = loaded[register];
            }
        }
        if bits & (1 << ARM_PC) != 0 {
            // `ARMWritePC` after a PC-loading LDM fetches through the bus and latches the word
            // the core had prefetched, so the bus needs the live pipeline first.
            self.publish(system);
            let cycles = match self.cpu.core.state.execution_mode {
                CpuMode::Arm => self.cpu.core.arm_write_pc(),
                CpuMode::Thumb => self.cpu.core.thumb_write_pc(),
            };
            self.cpu.core.state.cycles = self.cpu.core.state.cycles.wrapping_add(cycles);
        }
    }

    fn step_once(&mut self, system: *mut GbaSystem) {
        self.publish(system);
        self.cpu.step();
        self.after_step(system);
        let count = self.instructions.get().wrapping_add(1);
        self.instructions.set(count);
    }

    fn enter(&mut self, system: *mut GbaSystem) {
        self.install(system);
        self.cpu.core.state = unsafe { (*system).host().cpu.state };
        self.publish(system);
        self.sync_clock(system);
    }

    fn leave(&mut self, system: *mut GbaSystem) {
        self.publish_full(system);
        self.sync_clock(system);
        self.uninstall();
    }
}

impl gba_core::CpuExecutor for GbaExecutor {
    fn run_loop(&mut self, system: &mut GbaSystem) {
        let system = system as *mut GbaSystem;
        self.enter(system);
        let mut steps = 0u32;
        loop {
            if unsafe { (*system).link_asleep() } {
                break;
            }
            self.sync_clock(system);
            let next = self.next_event(system);
            if self.cpu.core.state.cycles >= next {
                self.process_events(system);
                break;
            }
            if self.sleeping(system) {
                if next != i32::MAX && next > self.cpu.core.state.cycles {
                    self.cpu.core.state.cycles = next;
                }
                self.process_events(system);
                break;
            }
            self.publish(system);
            self.step_once(system);
            steps += 1;
            if steps >= MAX_STEPS_PER_RUN_LOOP {
                // Keep the board clock moving even if the scheduler lost every event.
                self.process_events(system);
                break;
            }
        }
        self.leave(system);
    }

    fn step(&mut self, system: &mut GbaSystem) {
        let system = system as *mut GbaSystem;
        self.enter(system);
        for _ in 0..16 {
            self.sync_clock(system);
            let next = self.next_event(system);
            if self.cpu.core.state.cycles < next {
                break;
            }
            self.process_events(system);
        }
        if !self.sleeping(system) {
            self.step_once(system);
        }
        self.sync_clock(system);
        for _ in 0..16 {
            let next = self.next_event(system);
            if self.cpu.core.state.cycles < next {
                break;
            }
            self.process_events(system);
        }
        self.leave(system);
    }
}
