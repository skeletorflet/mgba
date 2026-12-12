//! One emulator type over the two machines, shaped for the GUI and the Lua bridge.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use feature_video_log::Logger;
use gb_overrides::Override as GbOverride;
use gba_battlechip::BattlechipGate;
use gba_core::GbaCore;
use gba_overrides::Override as GbaOverride;
use scripting::{
    Checksum, ChecksumType, GameInfo, MemoryBlock, MemoryBlockFlags, Platform as ScriptPlatform,
};

use crate::audio::Sample;
use crate::gb::GbSession;
use crate::gba::{BattlechipStatus, GbaSession, is_gba_rom};
use crate::sensors::SensorState;

/// Whether the loaded cartridge runs on the GBA or the Game Boy core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformKind {
    /// Game Boy / Game Boy Color.
    Gb,
    /// Game Boy Advance.
    Gba,
}

impl PlatformKind {
    /// Label for the status bar and the About dialog.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Gb => "Game Boy",
            Self::Gba => "Game Boy Advance",
        }
    }
}

/// A video layer or audio channel the loaded core exposes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channel {
    /// The id [`Emulator::enable_video_layer`] / [`Emulator::enable_audio_channel`] takes.
    pub id: usize,
    /// The user-visible name (`Background 0`, `PSG Channel 1`, ...).
    pub name: &'static str,
    /// A secondary description (`Square/Sweep`), when the core has one.
    pub detail: Option<&'static str>,
}

/// The cartridge header and ROM digests behind `File > ROM info…`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RomInfo {
    /// Internal title.
    pub title: String,
    /// Product code.
    pub code: String,
    /// Maker code.
    pub maker: String,
    /// Cartridge version.
    pub version: u8,
    /// ROM size in bytes.
    pub size: u64,
    /// CRC-32 of the ROM image.
    pub crc32: Option<u32>,
    /// MD5 digest of the ROM image.
    pub md5: Option<[u8; 16]>,
    /// SHA-1 digest of the ROM image.
    pub sha1: Option<[u8; 20]>,
}

/// The video memory, palette and I/O block behind the tile, palette and I/O viewers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoSnapshot {
    /// Which core produced the snapshot.
    pub platform: PlatformKind,
    /// Video RAM (Game Boy Advance: 96 KiB; Game Boy: both 8 KiB banks).
    pub vram: Vec<u8>,
    /// Raw palette entries in the cores' RGB555 order.
    pub palette: Vec<u16>,
    /// The I/O block: Game Boy Advance words are little-endian, Game Boy is bytes from 0xFF00.
    pub io: Vec<u8>,
    /// Sprite attribute table (Game Boy Advance: 1 KiB; Game Boy: 160 bytes).
    pub oam: Vec<u8>,
    /// Whether the Game Boy is running in Color mode.
    pub cgb: bool,
}

/// A loaded machine.
pub enum Emulator {
    /// Game Boy / Game Boy Color.
    Gb(Box<GbSession>),
    /// Game Boy Advance.
    Gba(Box<GbaSession>),
}

impl Emulator {
    /// Loads a ROM from disk and optionally forces the Game Boy model.
    pub fn open_with_model(
        path: &Path,
        model: Option<&str>,
        bios: Option<&[u8]>,
    ) -> Result<Self, String> {
        let rom = Self::read_rom(path)?;
        Self::from_rom_with_model(rom, model, bios)
    }

    /// Builds the machine for already-read ROM bytes with the window's model rule.
    pub fn from_rom_gui(
        rom: Vec<u8>,
        model: Option<&str>,
        bios: Option<&[u8]>,
    ) -> Result<Self, String> {
        if is_gba_rom(&rom) {
            Self::from_rom_with_model(rom, None, bios)
        } else {
            Self::from_rom_with_model(rom, model, bios)
        }
    }

    /// Reads a ROM image from disk, opening `.zip` and `.lzma` archives.
    pub fn read_rom(path: &Path) -> Result<Vec<u8>, String> {
        Self::read_rom_entry(path).map(|(rom, _)| rom)
    }

    /// Reads a ROM image and reports the archive entry it came from, if any.
    pub fn read_rom_entry(path: &Path) -> Result<(Vec<u8>, Option<String>), String> {
        let loaded = crate::rom_file::read(path)?;
        if loaded.bytes.is_empty() {
            return Err(match loaded.entry.as_deref() {
                Some(entry) => format!("archive entry {entry} in {} is empty", path.display()),
                None => format!("{} is empty", path.display()),
            });
        }
        Ok((loaded.bytes, loaded.entry))
    }

    /// Reads a boot ROM image from disk.
    pub fn read_bios(path: &Path) -> Result<Vec<u8>, String> {
        let bios = std::fs::read(path)
            .map_err(|error| format!("cannot read BIOS {}: {error}", path.display()))?;
        if bios.is_empty() {
            return Err(format!("the BIOS {} is empty", path.display()));
        }
        Ok(bios)
    }

    /// Creates the machine that matches `rom`, optionally forcing the Game Boy model.
    pub fn from_rom_with_model(
        rom: Vec<u8>,
        model: Option<&str>,
        bios: Option<&[u8]>,
    ) -> Result<Self, String> {
        if is_gba_rom(&rom) {
            if model.is_some() {
                return Err("--model is a Game Boy option".to_owned());
            }
            GbaSession::new(rom, bios).map(|session| Self::Gba(Box::new(session)))
        } else {
            GbSession::new(rom, model, bios).map(|session| Self::Gb(Box::new(session)))
        }
    }

    /// Boots a GBA BIOS with no cartridge (`File > Boot BIOS`).
    ///
    /// # Errors
    ///
    /// Returns the core's BIOS rejection message when the image is not a 16 KiB GBA boot ROM.
    pub fn boot_gba_bios(bios: &[u8]) -> Result<Self, String> {
        GbaSession::new_bios_only(bios).map(|session| Self::Gba(Box::new(session)))
    }

    /// `GBAYankROM` / `GBYankROM`: hides the cartridge until reset or reload.
    pub fn yank_rom(&mut self) -> bool {
        match self {
            Self::Gb(session) => session.yank_rom(),
            Self::Gba(session) => {
                let Some(system) = session.core.system_mut() else {
                    return false;
                };
                system.yank_rom();
                true
            }
        }
    }

    /// Sets the GBA solar sensor level (`0..=10`).
    pub fn set_solar_level(&mut self, level: u8) -> bool {
        match self {
            Self::Gba(session) => {
                session.set_solar_level(level);
                true
            }
            Self::Gb(_) => false,
        }
    }

    /// The configured GBA solar level.
    #[must_use]
    pub fn solar_level(&self) -> Option<u8> {
        match self {
            Self::Gba(session) => Some(session.solar_level()),
            Self::Gb(_) => None,
        }
    }

    /// Samples the GBA solar sensor.
    #[must_use]
    pub fn luminance(&mut self) -> Option<u8> {
        match self {
            Self::Gba(session) => session.luminance(),
            Self::Gb(_) => None,
        }
    }

    /// Replaces the GBA tilt/gyroscope readings.
    pub fn set_sensor_state(&mut self, state: SensorState) -> bool {
        match self {
            Self::Gba(session) => {
                session.set_sensor_state(state);
                true
            }
            Self::Gb(_) => false,
        }
    }

    /// The GBA tilt/gyroscope readings.
    #[must_use]
    pub fn sensor_state(&self) -> Option<SensorState> {
        match self {
            Self::Gba(session) => Some(session.sensor_state()),
            Self::Gb(_) => None,
        }
    }

    /// `_GBACoreAdjustVideoLayer` over the session's tracked offsets.
    pub fn set_video_layer_offset(&mut self, id: usize, x: i32, y: i32) -> bool {
        match self {
            Self::Gba(session) => {
                session.set_video_layer_offset(id, x, y);
                true
            }
            Self::Gb(_) => false,
        }
    }

    /// Moves every GBA sprite by `(x, y)`.
    pub fn set_obj_offset(&mut self, x: i32, y: i32) -> bool {
        match self {
            Self::Gba(session) => {
                session.set_obj_offset(x, y);
                true
            }
            Self::Gb(_) => false,
        }
    }

    /// Moves one GBA hardware window by `(x, y)`.
    pub fn set_window_offset(&mut self, index: usize, x: i32, y: i32) -> bool {
        match self {
            Self::Gba(session) => {
                session.set_window_offset(index, x, y);
                true
            }
            Self::Gb(_) => false,
        }
    }

    /// The last applied offset for a layer id.
    #[must_use]
    pub fn layer_offset(&self, id: usize) -> (i32, i32) {
        match self {
            Self::Gba(session) => session.layer_offset(id),
            Self::Gb(_) => (0, 0),
        }
    }

    /// Clears every layer offset.
    pub fn reset_layer_offsets(&mut self) {
        if let Self::Gba(session) = self {
            session.reset_layer_offsets();
        }
    }

    /// Attaches the BattleChip Gate.
    ///
    /// # Errors
    ///
    /// Returns the serial unit's rejection message (usually a running link session).
    pub fn attach_battlechip(&mut self, gate: BattlechipGate) -> Result<(), String> {
        match self {
            Self::Gba(session) => session.attach_battlechip(gate),
            Self::Gb(_) => Err("the BattleChip Gate is a Game Boy Advance peripheral".to_owned()),
        }
    }

    /// Removes the BattleChip Gate.
    pub fn detach_battlechip(&mut self) {
        if let Self::Gba(session) = self {
            session.detach_battlechip();
        }
    }

    /// The attached BattleChip Gate flavor and chip ID.
    #[must_use]
    pub fn battlechip_status(&self) -> Option<BattlechipStatus> {
        match self {
            Self::Gba(session) => session.battlechip_status(),
            Self::Gb(_) => None,
        }
    }

    /// Installs a Pocket Cam frame.
    pub fn set_camera_image(
        &mut self,
        data: Vec<u8>,
        stride: usize,
        format: gb_machine::ColorFormat,
        width: u32,
        height: u32,
    ) -> bool {
        match self {
            Self::Gb(session) => session.set_camera_image(data, stride, format, width, height),
            Self::Gba(_) => false,
        }
    }

    /// Removes the Pocket Cam frame.
    pub fn clear_camera_image(&mut self) -> bool {
        match self {
            Self::Gb(session) => session.clear_camera_image(),
            Self::Gba(_) => false,
        }
    }

    /// The installed camera frame's dimensions and layout.
    #[must_use]
    pub fn camera_frame(&self) -> Option<(u32, u32, usize, gb_machine::ColorFormat)> {
        match self {
            Self::Gb(session) => session.camera_frame(),
            Self::Gba(_) => None,
        }
    }

    /// The installed camera frame's pixels.
    #[must_use]
    pub fn camera_data(&self) -> Option<Vec<u8>> {
        match self {
            Self::Gb(session) => session.camera_data(),
            Self::Gba(_) => None,
        }
    }

    /// Installs the `.mvl` logging proxy.
    pub fn install_video_log(&mut self, logger: Rc<RefCell<Logger>>) -> bool {
        match self {
            Self::Gb(session) => session.install_video_log(logger),
            Self::Gba(session) => session.install_video_log(logger),
        }
    }

    /// Removes the `.mvl` logging proxy.
    pub fn remove_video_log(&mut self) {
        match self {
            Self::Gb(session) => session.remove_video_log(),
            Self::Gba(session) => session.remove_video_log(),
        }
    }

    /// `_GBACoreStartVideoLog` / `_GBCoreStartVideoLog`.
    pub fn start_video_log(&mut self) {
        match self {
            Self::Gb(session) => session.core.start_video_log(),
            Self::Gba(session) => session.core.start_video_log(),
        }
    }

    /// `_GBACoreEndVideoLog` / `_GBCoreEndVideoLog`.
    pub fn end_video_log(&mut self) {
        match self {
            Self::Gb(session) => session.core.end_video_log(),
            Self::Gba(session) => session.core.end_video_log(),
        }
    }

    /// Which core is running.
    #[must_use]
    pub const fn kind(&self) -> PlatformKind {
        match self {
            Self::Gb(_) => PlatformKind::Gb,
            Self::Gba(_) => PlatformKind::Gba,
        }
    }

    /// The scripting platform constant.
    #[must_use]
    pub const fn script_platform(&self) -> ScriptPlatform {
        match self {
            Self::Gb(_) => ScriptPlatform::Gb,
            Self::Gba(_) => ScriptPlatform::Gba,
        }
    }

    /// The model shown in the status bar (`GBA`, `DMG`, `CGB`, `SGB`, ...).
    #[must_use]
    pub fn model_label(&self) -> String {
        match self {
            Self::Gb(session) => session.model_name().to_owned(),
            Self::Gba(_) => "GBA".to_owned(),
        }
    }

    /// The cartridge title.
    #[must_use]
    pub fn title(&self) -> String {
        match self {
            Self::Gb(session) => session.title(),
            Self::Gba(session) => session.title(),
        }
    }

    /// Advances one frame.
    pub fn run_frame(&mut self) {
        match self {
            Self::Gb(session) => session.run_frame(),
            Self::Gba(session) => session.run_frame(),
        }
    }

    /// Resets the machine.
    pub fn reset(&mut self) {
        match self {
            Self::Gb(session) => session.reset(),
            Self::Gba(session) => session.reset(),
        }
    }

    /// Executes a single instruction.
    pub fn step(&mut self) {
        match self {
            Self::Gb(session) => session.core.step(),
            Self::Gba(session) => session.core.step(),
        }
    }

    /// Sets the emulated key bitfield.
    pub fn set_keys(&mut self, keys: u32) {
        match self {
            Self::Gb(session) => session.set_keys(keys),
            Self::Gba(session) => session.set_keys(keys),
        }
    }

    /// Adds keys to the emulated key bitfield.
    pub fn add_keys(&mut self, keys: u32) {
        match self {
            Self::Gb(session) => session.core.add_keys(keys),
            Self::Gba(session) => session.core.add_keys(keys),
        }
    }

    /// Clears keys from the emulated key bitfield.
    pub fn clear_keys(&mut self, keys: u32) {
        match self {
            Self::Gb(session) => session.core.clear_keys(keys),
            Self::Gba(session) => session.core.clear_keys(keys),
        }
    }

    /// The current key bitfield.
    #[must_use]
    pub fn keys(&self) -> u32 {
        match self {
            Self::Gb(session) => session.keys(),
            Self::Gba(session) => session.keys(),
        }
    }

    /// Attaches the Dolphin TCP client (GBA only).
    pub fn attach_dolphin(
        &mut self,
        host: &str,
        data_port: u16,
        clock_port: u16,
    ) -> Result<(), String> {
        match self {
            Self::Gba(session) => session.attach_dolphin(host, data_port, clock_port),
            Self::Gb(_) => Err("Dolphin links are a Game Boy Advance peripheral".to_owned()),
        }
    }

    /// Removes the Dolphin client.
    pub fn detach_dolphin(&mut self) {
        if let Self::Gba(session) = self {
            session.detach_dolphin();
        }
    }

    /// The Dolphin link state, when one is attached.
    #[must_use]
    pub fn dolphin_status(&self) -> Option<crate::peripherals::DolphinStatus> {
        match self {
            Self::Gba(session) => session.dolphin_status(),
            Self::Gb(_) => None,
        }
    }

    /// Attaches the Game Boy Player driver (GBA only).
    pub fn attach_gbp(&mut self) -> Result<(), String> {
        match self {
            Self::Gba(session) => session.attach_gbp(),
            Self::Gb(_) => Err("the Game Boy Player is a Game Boy Advance peripheral".to_owned()),
        }
    }

    /// Removes the Game Boy Player driver.
    pub fn detach_gbp(&mut self) {
        if let Self::Gba(session) = self {
            session.detach_gbp();
        }
    }

    /// The Game Boy Player state, when one is attached.
    #[must_use]
    pub fn gbp_status(&self) -> Option<crate::peripherals::GbpStatus> {
        match self {
            Self::Gba(session) => session.gbp_status(),
            Self::Gb(_) => None,
        }
    }

    /// Attaches the Game Boy Printer (Game Boy only), writing prints under `base`.
    pub fn attach_printer(&mut self, base: std::path::PathBuf) -> Result<(), String> {
        match self {
            Self::Gb(session) => {
                session.attach_printer(crate::peripherals::PrinterController::new(base))
            }
            Self::Gba(_) => Err("the Game Boy Printer is a Game Boy peripheral".to_owned()),
        }
    }

    /// Removes the Game Boy Printer.
    pub fn detach_printer(&mut self) {
        if let Self::Gb(session) = self {
            session.detach_printer();
        }
    }

    /// The printer activity, when one is attached.
    #[must_use]
    pub fn printer_status(&self) -> Option<crate::peripherals::PrinterStatus> {
        match self {
            Self::Gb(session) => session.printer_status(),
            Self::Gba(_) => None,
        }
    }

    /// Frames executed since reset.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        match self {
            Self::Gb(session) => session.frame_counter(),
            Self::Gba(session) => session.frame_counter(),
        }
    }

    /// Cycles in the current frame.
    #[must_use]
    pub fn frame_cycles(&self) -> i32 {
        match self {
            Self::Gb(session) => session.core.frame_cycles(),
            Self::Gba(session) => session.core.frame_cycles(),
        }
    }

    /// Clock frequency.
    #[must_use]
    pub fn frequency(&self) -> i32 {
        match self {
            Self::Gb(session) => session.core.frequency(),
            Self::Gba(session) => session.core.frequency(),
        }
    }

    /// The audio unit's native sample rate.
    #[must_use]
    pub fn audio_sample_rate(&self) -> u32 {
        match self {
            Self::Gb(session) => session.audio_sample_rate(),
            Self::Gba(session) => session.audio_sample_rate(),
        }
    }

    /// The audio frames produced by the most recent `run_frame`.
    #[must_use]
    pub fn audio_samples(&self) -> &[Sample] {
        match self {
            Self::Gb(session) => session.audio_samples(),
            Self::Gba(session) => session.audio_samples(),
        }
    }

    /// Drains the audio the stepped instructions produced without a whole frame.
    pub fn drain_audio(&mut self) {
        match self {
            Self::Gb(session) => session.drain_audio(),
            Self::Gba(session) => session.drain_audio(),
        }
    }

    /// The cartridge's save media, if it has any.
    pub fn save_media(&mut self) -> Option<Vec<u8>> {
        match self {
            Self::Gb(session) => session.save_media(),
            Self::Gba(session) => session.save_media(),
        }
    }

    /// Loads a `.sav` file into the cartridge's save media.
    pub fn load_save_media(&mut self, data: &[u8]) -> bool {
        match self {
            Self::Gb(session) => session.load_save_media(data),
            Self::Gba(session) => session.load_save_media(data),
        }
    }

    /// Makes sure the cartridge exposes save media, even if the game never touches it.
    pub fn ensure_save_media(&mut self) -> bool {
        match self {
            Self::Gb(session) => session.ensure_save_media(),
            Self::Gba(session) => session.ensure_save_media(),
        }
    }

    /// Gloabl cycle counter.
    #[must_use]
    pub fn current_cycle(&self) -> u64 {
        match self {
            Self::Gb(session) => session
                .core
                .system()
                .map_or(0, |system| system.global_cycles),
            Self::Gba(session) => session
                .core
                .system()
                .map_or(0, |system| system.host().clock.global_cycles),
        }
    }

    /// The ROM size in bytes.
    #[must_use]
    pub fn rom_size(&mut self) -> i64 {
        match self {
            Self::Gb(session) => session.core.rom_size() as i64,
            Self::Gba(session) => session.core.rom_size() as i64,
        }
    }

    /// Title and product code for the Lua `emu` object.
    #[must_use]
    pub fn game_info(&self) -> GameInfo {
        match self {
            Self::Gb(session) => {
                let info = session.core.game_info();
                GameInfo {
                    title: text(&info.title),
                    code: text(&info.code),
                }
            }
            Self::Gba(session) => {
                let info = session.core.game_info();
                GameInfo {
                    title: text(&info.title),
                    code: text(&info.code),
                }
            }
        }
    }

    /// Computes a ROM checksum.
    #[must_use]
    pub fn checksum(&mut self, kind: ChecksumType) -> Option<Checksum> {
        match self {
            Self::Gb(session) => {
                let bytes = session.core.checksum(match kind {
                    ChecksumType::Crc32 => gb_core::ChecksumType::Crc32,
                    ChecksumType::Md5 => gb_core::ChecksumType::Md5,
                    ChecksumType::Sha1 => gb_core::ChecksumType::Sha1,
                });
                checksum(kind, &bytes)
            }
            Self::Gba(session) => {
                let bytes = session.core.checksum(match kind {
                    ChecksumType::Crc32 => gba_core::ChecksumType::Crc32,
                    ChecksumType::Md5 => gba_core::ChecksumType::Md5,
                    ChecksumType::Sha1 => gba_core::ChecksumType::Sha1,
                });
                checksum(kind, &bytes)
            }
        }
    }

    /// The video layers the loaded core can toggle (`Video > Video layers`).
    #[must_use]
    pub fn video_layers(&self) -> Vec<Channel> {
        match self {
            Self::Gb(session) => session
                .core
                .list_video_layers()
                .iter()
                .map(|layer| Channel {
                    id: layer.id as usize,
                    name: layer.visible_name,
                    detail: Some(layer.visible_type).filter(|kind| !kind.is_empty()),
                })
                .collect(),
            Self::Gba(session) => session
                .core
                .list_video_layers()
                .iter()
                .map(|layer| Channel {
                    id: layer.id,
                    name: layer.visible_name,
                    detail: layer.visible_type,
                })
                .collect(),
        }
    }

    /// The audio channels the loaded core can toggle (`Audio > Channels`).
    #[must_use]
    pub fn audio_channels(&self) -> Vec<Channel> {
        match self {
            Self::Gb(session) => session
                .core
                .list_audio_channels()
                .iter()
                .map(|channel| Channel {
                    id: channel.id as usize,
                    name: channel.visible_name,
                    detail: Some(channel.visible_type).filter(|kind| !kind.is_empty()),
                })
                .collect(),
            Self::Gba(session) => session
                .core
                .list_audio_channels()
                .iter()
                .map(|channel| Channel {
                    id: channel.id,
                    name: channel.visible_name,
                    detail: channel.visible_type,
                })
                .collect(),
        }
    }

    /// Enables or disables one video layer, by the id [`Emulator::video_layers`] reports.
    pub fn enable_video_layer(&mut self, id: usize, enabled: bool) {
        match self {
            Self::Gb(session) => session.core.enable_video_layer(id as u32, enabled),
            Self::Gba(session) => session.core.enable_video_layer(id, enabled),
        }
    }

    /// Enables or disables one audio channel, by the id [`Emulator::audio_channels`] reports.
    pub fn enable_audio_channel(&mut self, id: usize, enabled: bool) {
        match self {
            Self::Gb(session) => session.core.enable_audio_channel(id, enabled),
            Self::Gba(session) => session.core.enable_audio_channel(id, enabled),
        }
    }

    /// The cartridge header, ROM size and checksums shown by `File > ROM info…`.
    pub fn rom_info(&mut self) -> RomInfo {
        let (title, code, maker, version) = match self {
            Self::Gb(session) => {
                let info = session.core.game_info();
                (
                    text(&info.title),
                    text(&info.code),
                    text(&info.maker),
                    info.version,
                )
            }
            Self::Gba(session) => {
                let info = session.core.game_info();
                (
                    text(&info.title),
                    text(&info.code),
                    text(&info.maker),
                    info.version,
                )
            }
        };
        let size = self.rom_size().max(0) as u64;
        let crc32 = match self.checksum(ChecksumType::Crc32) {
            Some(Checksum::Crc32(crc)) => Some(crc),
            _ => None,
        };
        let md5 = match self.checksum(ChecksumType::Md5) {
            Some(Checksum::Md5(digest)) => Some(digest),
            _ => None,
        };
        let sha1 = match self.checksum(ChecksumType::Sha1) {
            Some(Checksum::Sha1(digest)) => Some(digest),
            _ => None,
        };
        RomInfo {
            title,
            code,
            maker,
            version,
            size,
            crc32,
            md5,
            sha1,
        }
    }

    /// Serialises the machine.
    pub fn save_state(&mut self) -> Vec<u8> {
        match self {
            Self::Gb(session) => session.save_state(),
            Self::Gba(session) => session.save_state(),
        }
    }

    /// Restores a state (and refreshes the renderer mirrors / display registers).
    pub fn load_state(&mut self, state: &[u8]) -> bool {
        match self {
            Self::Gb(session) => session.load_state(state),
            Self::Gba(session) => session.load_state(state),
        }
    }

    /// The visible framebuffer size.
    #[must_use]
    pub fn screen_size(&self) -> (usize, usize) {
        match self {
            Self::Gb(session) => session.screen_size(),
            Self::Gba(session) => session.screen_size(),
        }
    }

    /// Whether the SGB border toggle applies to this cartridge.
    #[must_use]
    pub fn supports_sgb_border(&self) -> bool {
        match self {
            Self::Gb(session) => session.is_sgb(),
            Self::Gba(_) => false,
        }
    }

    /// Turns SGB border composition on or off.
    pub fn set_sgb_border(&mut self, enable: bool) {
        if let Self::Gb(session) = self {
            session.set_sgb_border(enable);
        }
    }

    /// Calls `f` with the renderer's `(stride, pixels)`.
    pub fn with_pixels<R>(&self, f: impl FnOnce(usize, &[u32]) -> R) -> R {
        match self {
            Self::Gb(session) => session.with_pixels(f),
            Self::Gba(session) => session.with_pixels(f),
        }
    }

    /// Whether the GBA OpenGL sink is installed (always `false` for Game Boy).
    #[must_use]
    pub fn gl_active(&self) -> bool {
        match self {
            Self::Gb(_) => false,
            Self::Gba(session) => session.gl_active(),
        }
    }

    /// The GBA driver's `GL_VERSION` while the OpenGL sink is installed.
    #[must_use]
    pub fn gl_version(&self) -> Option<String> {
        match self {
            Self::Gb(_) => None,
            Self::Gba(session) => session.gl_version(),
        }
    }

    /// The last GL readback error, once.
    pub fn take_gl_error(&self) -> Option<String> {
        match self {
            Self::Gb(_) => None,
            Self::Gba(session) => session.take_gl_error(),
        }
    }

    /// Installs the OpenGL sink (`Some`) or the software rasterizer (`None`) on a GBA machine.
    ///
    /// Game Boy machines always stay on software and ignore the request.
    ///
    /// # Errors
    ///
    /// Returns the shader compile/link or GL object-creation error when OpenGL cannot start;
    /// the previous sink stays installed.
    pub fn set_gba_gl(
        &mut self,
        gl: Option<&'static eframe::glow::Context>,
    ) -> Result<Option<String>, String> {
        let Self::Gba(session) = self else {
            return Ok(None);
        };
        match gl {
            Some(gl) => session.enable_gl(gl).map(Some),
            None => {
                session.disable_gl();
                Ok(None)
            }
        }
    }

    /// Copies the visible pixels into `output` (`width * height` words).
    pub fn copy_screen(&self, output: &mut [u32], width: usize, height: usize) -> bool {
        let mut copied = false;
        self.with_pixels(|stride, pixels| {
            if stride < width || pixels.len() < stride * height {
                return;
            }
            for y in 0..height {
                let source = &pixels[y * stride..y * stride + width];
                output[y * width..(y + 1) * width].copy_from_slice(source);
            }
            copied = true;
        });
        copied
    }

    /// FNV-1a hash of the visible framebuffer (`width * height` 32-bit pixels, row padding
    /// excluded), used by the rewind smoke check and the rewind ring.
    #[must_use]
    pub fn screen_hash(&self) -> u64 {
        let (width, height) = self.screen_size();
        self.with_pixels(|stride, pixels| {
            let mut hash = crate::rewind::FNV_OFFSET_BASIS;
            if width == 0 || height == 0 || stride < width || pixels.len() < stride * height {
                return hash;
            }
            for y in 0..height {
                for &pixel in &pixels[y * stride..y * stride + width] {
                    for byte in pixel.to_le_bytes() {
                        hash ^= u64::from(byte);
                        hash = hash.wrapping_mul(crate::rewind::FNV_PRIME);
                    }
                }
            }
            hash
        })
    }

    /// Puts a previously captured framebuffer back into the renderer after a rewind.
    ///
    /// The Game Boy renderer is reinstalled because the machine renderer trait has no
    /// `putPixels`; the GBA rasterizer has one, so its framebuffer is overwritten in place.
    pub fn restore_pixels(&mut self, stride: usize, pixels: &[u32]) {
        if pixels.is_empty() {
            return;
        }
        match self {
            Self::Gb(session) => session.restore_pixels(stride, pixels),
            Self::Gba(session) => session.put_pixels(stride, pixels),
        }
    }

    /// Reads a byte through the bus.
    pub fn bus_read8(&mut self, address: u32) -> u32 {
        match self {
            Self::Gb(session) => session.core.bus_read8(address),
            Self::Gba(session) => session.core.bus_read8(address),
        }
    }

    /// Reads a halfword through the bus.
    pub fn bus_read16(&mut self, address: u32) -> u32 {
        match self {
            Self::Gb(session) => session.core.bus_read16(address),
            Self::Gba(session) => session.core.bus_read16(address),
        }
    }

    /// Reads a word through the bus.
    pub fn bus_read32(&mut self, address: u32) -> u32 {
        match self {
            Self::Gb(session) => session.core.bus_read32(address),
            Self::Gba(session) => session.core.bus_read32(address),
        }
    }

    /// Writes a byte through the bus.
    pub fn bus_write8(&mut self, address: u32, value: u8) {
        match self {
            Self::Gb(session) => session.core.bus_write8(address, value),
            Self::Gba(session) => session.core.bus_write8(address, value),
        }
    }

    /// Writes a halfword through the bus.
    pub fn bus_write16(&mut self, address: u32, value: u16) {
        match self {
            Self::Gb(session) => session.core.bus_write16(address, value),
            Self::Gba(session) => session.core.bus_write16(address, value),
        }
    }

    /// Writes a word through the bus.
    pub fn bus_write32(&mut self, address: u32, value: u32) {
        match self {
            Self::Gb(session) => session.core.bus_write32(address, value),
            Self::Gba(session) => session.core.bus_write32(address, value),
        }
    }

    /// Reads a byte from raw memory.
    pub fn raw_read8(&mut self, address: u32, segment: i32) -> u32 {
        match self {
            Self::Gb(session) => session.core.raw_read8(address, segment),
            Self::Gba(session) => u32::from(session.core.raw_read8(address, segment)),
        }
    }

    /// Reads a halfword from raw memory.
    pub fn raw_read16(&mut self, address: u32, segment: i32) -> u32 {
        match self {
            Self::Gb(session) => session.core.raw_read16(address, segment),
            Self::Gba(session) => u32::from(session.core.raw_read16(address, segment)),
        }
    }

    /// Reads a word from raw memory.
    pub fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        match self {
            Self::Gb(session) => session.core.raw_read32(address, segment),
            Self::Gba(session) => session.core.raw_read32(address, segment),
        }
    }

    /// Writes a byte to raw memory.
    pub fn raw_write8(&mut self, address: u32, segment: i32, value: u8) {
        match self {
            Self::Gb(session) => session.core.raw_write8(address, segment, value),
            Self::Gba(session) => session.core.raw_write8(address, segment, value),
        }
    }

    /// Writes a halfword to raw memory.
    pub fn raw_write16(&mut self, address: u32, segment: i32, value: u16) {
        match self {
            Self::Gb(session) => session.core.raw_write16(address, segment, value),
            Self::Gba(session) => session.core.raw_write16(address, segment, value),
        }
    }

    /// Writes a word to raw memory.
    pub fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        match self {
            Self::Gb(session) => session.core.raw_write32(address, segment, value),
            Self::Gba(session) => session.core.raw_write32(address, segment, value),
        }
    }

    /// Reads a CPU register by name.
    pub fn read_register(&mut self, name: &str) -> Option<i32> {
        match self {
            Self::Gb(session) => session.core.read_register(name),
            Self::Gba(session) => session.core.read_register(name),
        }
    }

    /// The address of the instruction the CPU is about to execute.
    ///
    /// The ARM core keeps the pipeline PC in `r15` (`instruction + 8` in ARM mode, `+ 4` in
    /// Thumb mode); the SM83 exposes the next instruction address directly.
    pub fn pc_address(&mut self) -> u32 {
        match self {
            Self::Gb(session) => session.core.read_register("pc").unwrap_or(0) as u32,
            Self::Gba(session) => {
                let pc = session.core.read_register("pc").unwrap_or(0) as u32;
                let cpsr = session.core.read_register("cpsr").unwrap_or(0) as u32;
                let width = if cpsr & 0x20 != 0 { 4 } else { 8 };
                pc.wrapping_sub(width)
            }
        }
    }

    /// Writes a CPU register by name.
    pub fn write_register(&mut self, name: &str, value: i32) -> bool {
        match self {
            Self::Gb(session) => session.core.write_register(name, value),
            Self::Gba(session) => session.core.write_register(name, value),
        }
    }

    /// The memory map for the Lua `emu.memory` table.
    #[must_use]
    pub fn memory_blocks(&mut self) -> Vec<MemoryBlock> {
        match self {
            Self::Gb(session) => session
                .core
                .list_memory_blocks()
                .iter()
                .map(|block| MemoryBlock {
                    id: block.id as usize,
                    internal_name: block.internal_name.to_owned(),
                    short_name: block.short_name.to_owned(),
                    long_name: block.long_name.to_owned(),
                    start: block.start,
                    end: block.end,
                    size: block.size as u32,
                    flags: MemoryBlockFlags(block.flags.0),
                    max_segment: block.max_segment,
                    segment_start: block.segment_start,
                })
                .collect(),
            Self::Gba(session) => session
                .core
                .list_memory_blocks()
                .iter()
                .map(|block| MemoryBlock {
                    id: usize::try_from(block.id).unwrap_or(usize::MAX),
                    internal_name: block.internal_name.to_owned(),
                    short_name: block.short_name.to_owned(),
                    long_name: block.long_name.to_owned(),
                    start: block.start,
                    end: block.end,
                    size: block.size as u32,
                    flags: MemoryBlockFlags(block.flags.0),
                    max_segment: block.max_segment,
                    segment_start: block.segment_start,
                })
                .collect(),
        }
    }

    /// Copies one memory block by id, for the memory viewer, search and access log.
    pub fn memory_block(&mut self, id: usize) -> Option<Vec<u8>> {
        match self {
            Self::Gb(session) => {
                let id = u32::try_from(id).ok()?;
                session.core.get_memory_block(id).map(|(bytes, _)| bytes)
            }
            Self::Gba(session) => session
                .core
                .get_memory_block(id)
                .map(|(bytes, _)| bytes.to_vec()),
        }
    }

    /// Snapshots the memory the asset viewers decode.
    pub fn video_snapshot(&mut self) -> Option<VideoSnapshot> {
        match self {
            Self::Gb(session) => {
                let system = session.core.system()?;
                Some(VideoSnapshot {
                    platform: PlatformKind::Gb,
                    vram: system.vram.to_vec(),
                    palette: system.video.palette.to_vec(),
                    io: system.io.to_vec(),
                    oam: system.oam.to_vec(),
                    cgb: system.model.is_cgb(),
                })
            }
            Self::Gba(session) => {
                let system = session.core.system()?;
                let io = system
                    .host()
                    .io
                    .io()
                    .iter()
                    .flat_map(|word| word.to_le_bytes())
                    .collect();
                Some(VideoSnapshot {
                    platform: PlatformKind::Gba,
                    vram: system.host().vram.clone(),
                    palette: system
                        .host()
                        .pram
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|bytes| u16::from_le_bytes(*bytes))
                        .collect(),
                    io,
                    oam: system.host().oam.to_vec(),
                    cgb: false,
                })
            }
        }
    }

    /// The key the override database uses for this cartridge: `gba:AGFE` or `gb:........`.
    pub fn override_key(&mut self) -> Option<String> {
        match self {
            Self::Gb(session) => {
                let system = session.core.system()?;
                let header = system.rom.get(0x100..0x150)?;
                Some(format!("gb:{:08X}", gb_machine::crc32(header)))
            }
            Self::Gba(session) => {
                let system = session.core.system()?;
                let code = system.host().rom.get(0xAC..0xB0)?;
                Some(format!(
                    "gba:{}",
                    code.iter()
                        .map(|&byte| char::from(byte))
                        .collect::<String>()
                ))
            }
        }
    }

    /// Replaces this machine's Game Boy Advance override and resets it.
    pub fn apply_gba_override(&mut self, override_: GbaOverride) -> bool {
        if let Self::Gba(session) = self {
            session.core.set_override(override_);
            session.core.reset();
            true
        } else {
            false
        }
    }

    /// Replaces this machine's Game Boy override and resets it.
    pub fn apply_gb_override(&mut self, override_: GbOverride) -> bool {
        if let Self::Gb(session) = self {
            session.core.set_override(override_);
            session.core.reset();
            true
        } else {
            false
        }
    }

    /// The machine as the cheat modules see it.
    pub(crate) fn gba_core_mut(&mut self) -> Option<&mut GbaCore> {
        match self {
            Self::Gba(session) => Some(&mut session.core),
            Self::Gb(_) => None,
        }
    }

    /// Whether the loaded cartridge has an e-Reader (`HW_EREADER`).
    #[must_use]
    pub fn has_ereader(&self) -> bool {
        match self {
            Self::Gba(session) => session.has_ereader(),
            Self::Gb(_) => false,
        }
    }

    /// Queues a decoded card on the e-Reader for the game's next scan.
    pub fn queue_ereader_card(&mut self, data: &[u8]) -> Result<(), String> {
        match self {
            Self::Gb(_) => Err("the e-Reader is a Game Boy Advance cartridge".to_owned()),
            Self::Gba(session) => {
                if !session.has_ereader() {
                    return Err("the loaded Game Boy Advance cartridge has no e-Reader".to_owned());
                }
                if session.queue_ereader_card(data) {
                    Ok(())
                } else {
                    Err("the e-Reader's card queue is full".to_owned())
                }
            }
        }
    }
}

fn text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| char::from(byte))
        .collect()
}

fn checksum(kind: ChecksumType, bytes: &[u8]) -> Option<Checksum> {
    fn fixed<const N: usize>(bytes: &[u8]) -> Option<[u8; N]> {
        bytes.try_into().ok()
    }
    match kind {
        ChecksumType::Crc32 => {
            fixed(bytes).map(|digest| Checksum::Crc32(u32::from_le_bytes(digest)))
        }
        ChecksumType::Md5 => fixed(bytes).map(Checksum::Md5),
        ChecksumType::Sha1 => fixed(bytes).map(Checksum::Sha1),
    }
}

/// Writes a `width`x`height` frame as a binary PPM (`P6`).
///
/// The renderers pack colours as `0x00BBGGRR` (`mColor` in the 32-bit build), so the PPM
/// channels are taken from the low three bytes in red, green, blue order.
pub fn write_ppm(path: &Path, frame: &[u32], width: usize, height: usize) -> Result<(), String> {
    let expected = width * height;
    if frame.len() < expected {
        return Err(format!(
            "framebuffer is {} pixels, expected {width}x{height}",
            frame.len()
        ));
    }
    let mut data = Vec::with_capacity(expected * 3 + 16);
    data.extend_from_slice(format!("P6\n{width} {height}\n255\n").as_bytes());
    for &pixel in &frame[..expected] {
        data.push((pixel & 0xFF) as u8);
        data.push(((pixel >> 8) & 0xFF) as u8);
        data.push(((pixel >> 16) & 0xFF) as u8);
    }
    std::fs::write(path, &data).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// The red, green and blue channels of one renderer pixel, packed as `0x00BBGGRR`.
fn rgb(pixel: u32) -> [u8; 3] {
    [
        (pixel & 0xFF) as u8,
        ((pixel >> 8) & 0xFF) as u8,
        ((pixel >> 16) & 0xFF) as u8,
    ]
}

/// Writes a `width`x`height` frame as an 8-bit RGB PNG.
pub fn write_png(path: &Path, frame: &[u32], width: usize, height: usize) -> Result<(), String> {
    let expected = width * height;
    if frame.len() < expected {
        return Err(format!(
            "framebuffer is {} pixels, expected {width}x{height}",
            frame.len()
        ));
    }
    let width = u32::try_from(width).map_err(|_| "the framebuffer is too wide".to_owned())?;
    let height = u32::try_from(height).map_err(|_| "the framebuffer is too tall".to_owned())?;
    let file = std::fs::File::create(path)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    let mut data = Vec::with_capacity(expected * 3);
    for &pixel in &frame[..expected] {
        data.extend_from_slice(&rgb(pixel));
    }
    writer
        .write_image_data(&data)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// Writes a frame as PNG or PPM, choosing by the path's extension.
///
/// The Lua `screenshot` call takes an arbitrary name, so the extension decides the format;
/// anything other than `.png` stays PPM, which is what the port wrote before.
pub fn write_image(path: &Path, frame: &[u32], width: usize, height: usize) -> Result<(), String> {
    let png = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
    if png {
        write_png(path, frame, width, height)
    } else {
        write_ppm(path, frame, width, height)
    }
}
