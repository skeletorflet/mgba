#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA cartridge override database (`src/gba/overrides.c`).
//!
//! The port keeps the shipped override table and the three configuration paths of the original:
//!
//! * [`find_config`] reads an `override.<ID>` section out of a configuration, parsing the
//!   `savetype`, `hardware` and `idleLoop` keys exactly like `GBAOverrideFindConfig`.
//! * [`find`] looks an ID up in [`SHIPPED`], applies the Classic NES Series (`F***`) fallback,
//!   and then layers any configuration section on top, like `GBAOverrideFind`.
//! * [`save`] writes an override back into a configuration in the format `GBAOverrideSave`
//!   produces, and [`IniConfig`] parses the resulting INI with the same semantics as the inih
//!   parser mGBA uses.
//! * [`apply`] and [`apply_defaults`] push an override at the emulator core, including the
//!   Pokémon ROM-hack detection of `GBAOverrideApplyDefaults`.
//!
//! Everything outside the override database sits behind two traits: [`Config`] replaces
//! `struct Configuration` and [`Gba`] replaces the parts of `struct GBA` the original touches.
//! The crate itself is safe Rust and performs no I/O.

use std::collections::HashMap;

/// Sentinel meaning "do not override the cartridge hardware".
pub const HW_NO_OVERRIDE: i32 = 0x8000;
/// Real-time clock hardware.
pub const HW_RTC: i32 = 1;
/// Rumble hardware.
pub const HW_RUMBLE: i32 = 2;
/// Light sensor (Boktai) hardware.
pub const HW_LIGHT_SENSOR: i32 = 4;
/// Gyroscope hardware.
pub const HW_GYRO: i32 = 8;
/// Tilt sensor hardware.
pub const HW_TILT: i32 = 16;
/// Game Boy Player hardware.
pub const HW_GB_PLAYER: i32 = 32;
/// Game Boy Player detection flag.
pub const HW_GB_PLAYER_DETECTION: i32 = 64;
/// e-Reader hardware.
pub const HW_EREADER: i32 = 128;
/// All GPIO-backed devices.
pub const HW_GPIO: i32 = HW_RTC | HW_RUMBLE | HW_LIGHT_SENSOR | HW_GYRO | HW_TILT;

/// Sentinel idle loop address meaning "leave the core default alone".
pub const IDLE_LOOP_NONE: u32 = 0xFFFF_FFFF;
/// The core should not remove idle loops.
pub const IDLE_LOOP_IGNORE: i32 = -1;
/// The core should remove detected idle loops.
pub const IDLE_LOOP_REMOVE: i32 = 0;
/// The core should detect idle loops.
pub const IDLE_LOOP_DETECT: i32 = 1;

/// `enum GBASavedataType` from `mgba/gba/interface.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum SaveType {
    AutoDetect = -1,
    ForceNone = 0,
    Sram = 1,
    Flash512 = 2,
    Flash1m = 3,
    Eeprom = 4,
    Eeprom512 = 5,
    Sram512 = 6,
}

impl SaveType {
    /// Converts the numeric `enum GBASavedataType` value, or `None` if it is not one.
    pub const fn from_raw(value: i32) -> Option<Self> {
        match value {
            -1 => Some(Self::AutoDetect),
            0 => Some(Self::ForceNone),
            1 => Some(Self::Sram),
            2 => Some(Self::Flash512),
            3 => Some(Self::Flash1m),
            4 => Some(Self::Eeprom),
            5 => Some(Self::Eeprom512),
            6 => Some(Self::Sram512),
            _ => None,
        }
    }

    /// Parses a `savetype` value; the original uses `strcasecmp` against each spelling.
    pub fn parse(value: &str) -> Option<Self> {
        if value.eq_ignore_ascii_case("SRAM") {
            Some(Self::Sram)
        } else if value.eq_ignore_ascii_case("SRAM512") {
            Some(Self::Sram512)
        } else if value.eq_ignore_ascii_case("EEPROM") {
            Some(Self::Eeprom)
        } else if value.eq_ignore_ascii_case("EEPROM512") {
            Some(Self::Eeprom512)
        } else if value.eq_ignore_ascii_case("FLASH512") {
            Some(Self::Flash512)
        } else if value.eq_ignore_ascii_case("FLASH1M") {
            Some(Self::Flash1m)
        } else if value.eq_ignore_ascii_case("NONE") {
            Some(Self::ForceNone)
        } else {
            None
        }
    }

    /// The spelling [`save`] writes for this type, or `None` for autodetection (which clears the
    /// key, matching `GBAOverrideSave` passing a null value).
    pub const fn ini_str(self) -> Option<&'static str> {
        match self {
            Self::AutoDetect => None,
            Self::ForceNone => Some("NONE"),
            Self::Sram => Some("SRAM"),
            Self::Sram512 => Some("SRAM512"),
            Self::Flash512 => Some("FLASH512"),
            Self::Flash1m => Some("FLASH1M"),
            Self::Eeprom => Some("EEPROM"),
            Self::Eeprom512 => Some("EEPROM512"),
        }
    }
}

/// `enum GBAUnlCartType` from `mgba/internal/gba/cart/unlicensed.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum UnlCartType {
    None = 0,
    Vfame = 1,
    Multicart = 2,
}

/// `struct GBACartridgeOverride`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Override {
    /// Four-character game code (`cart->id`).
    pub id: [u8; 4],
    /// Save hardware this cartridge uses.
    pub save_type: SaveType,
    /// Bit mask of `HW_*` devices, or [`HW_NO_OVERRIDE`].
    pub hardware: i32,
    /// Address of the game's idle loop, or [`IDLE_LOOP_NONE`].
    pub idle_loop: u32,
    /// Whether to enable the VBA GPIO compatibility bug.
    pub vba_bug_compat: bool,
}

impl Override {
    /// A default override for `id`: autodetect saves, no hardware override, no idle loop.
    pub const fn new(id: [u8; 4]) -> Self {
        Self {
            id,
            save_type: SaveType::AutoDetect,
            hardware: HW_NO_OVERRIDE,
            idle_loop: IDLE_LOOP_NONE,
            vba_bug_compat: false,
        }
    }
}

macro_rules! ov {
    ($id:literal, $save_type:ident, $hardware:expr, $idle_loop:expr) => {
        Override {
            id: *$id,
            save_type: SaveType::$save_type,
            hardware: $hardware,
            idle_loop: $idle_loop,
            vba_bug_compat: false,
        }
    };
}

/// The shipped override table, mirroring `_overrides` in `src/gba/overrides.c` in order.
pub static SHIPPED: &[Override] = &[
    ov!(b"AWRE", Flash512, 0, 0x8038810),
    ov!(b"AWRP", Flash512, 0, 0x8038810),
    ov!(b"AW2E", Flash512, 0, 0x8036E08),
    ov!(b"AW2P", Flash512, 0, 0x803719C),
    ov!(b"U3IJ", Eeprom, HW_RTC | HW_LIGHT_SENSOR, IDLE_LOOP_NONE),
    ov!(b"U3IE", Eeprom, HW_RTC | HW_LIGHT_SENSOR, IDLE_LOOP_NONE),
    ov!(b"U3IP", Eeprom, HW_RTC | HW_LIGHT_SENSOR, IDLE_LOOP_NONE),
    ov!(b"U32J", Eeprom, HW_RTC | HW_LIGHT_SENSOR, IDLE_LOOP_NONE),
    ov!(b"U32E", Eeprom, HW_RTC | HW_LIGHT_SENSOR, IDLE_LOOP_NONE),
    ov!(b"U32P", Eeprom, HW_RTC | HW_LIGHT_SENSOR, IDLE_LOOP_NONE),
    ov!(b"AC8J", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"AC8E", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"AC8P", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"BDKJ", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"ALGP", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"ALFJ", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"ALFE", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"ALFP", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"BDBE", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"BDBP", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"V49J", Sram, HW_RUMBLE, IDLE_LOOP_NONE),
    ov!(b"V49E", Sram, HW_RUMBLE, IDLE_LOOP_NONE),
    ov!(b"V49P", Sram, HW_RUMBLE, IDLE_LOOP_NONE),
    ov!(b"PEAJ", Flash1m, HW_EREADER, IDLE_LOOP_NONE),
    ov!(b"PSAJ", Flash1m, HW_EREADER, IDLE_LOOP_NONE),
    ov!(b"PSAE", Flash1m, HW_EREADER, IDLE_LOOP_NONE),
    ov!(b"AFXE", Flash512, 0, 0x8000428),
    ov!(b"BFTJ", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"2GBP", Sram, HW_RUMBLE, IDLE_LOOP_NONE),
    ov!(b"AI2E", ForceNone, 0, IDLE_LOOP_NONE),
    ov!(b"AI2P", ForceNone, 0, IDLE_LOOP_NONE),
    ov!(b"BGWJ", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"AGFE", Flash512, 0, 0x801353A),
    ov!(b"KHPJ", Eeprom, HW_TILT, IDLE_LOOP_NONE),
    ov!(b"BLJJ", Flash512, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"BLJK", Flash512, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"BLVJ", Flash512, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AREE", Sram, 0, 0x800032E),
    ov!(b"AZCE", Sram, 0, 0x80004E8),
    ov!(b"BSME", Eeprom, 0, 0x8000290),
    ov!(b"AXVJ", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXVE", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXVP", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXVI", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXVS", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXVD", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXVF", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXPJ", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXPE", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXPP", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXPI", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXPS", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXPD", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AXPF", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"BPEJ", Flash1m, HW_RTC, 0x80008C6),
    ov!(b"BPEE", Flash1m, HW_RTC, 0x80008C6),
    ov!(b"BPEP", Flash1m, HW_RTC, 0x80008C6),
    ov!(b"BPEI", Flash1m, HW_RTC, 0x80008C6),
    ov!(b"BPES", Flash1m, HW_RTC, 0x80008C6),
    ov!(b"BPED", Flash1m, HW_RTC, 0x80008C6),
    ov!(b"BPEF", Flash1m, HW_RTC, 0x80008C6),
    ov!(b"B24E", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"B24P", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPRJ", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPRE", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPRP", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPRI", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPRS", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPRD", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPRF", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPGJ", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPGE", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPGP", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPGI", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPGS", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPGD", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BPGF", Flash1m, 0, IDLE_LOOP_NONE),
    ov!(b"BR4J", Flash512, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"AR8E", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"AROP", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"BKAJ", Flash1m, HW_RTC, IDLE_LOOP_NONE),
    ov!(b"U33J", Eeprom, HW_RTC | HW_LIGHT_SENSOR, IDLE_LOOP_NONE),
    ov!(b"ASLE", ForceNone, 0, IDLE_LOOP_NONE),
    ov!(b"ASLF", ForceNone, 0, IDLE_LOOP_NONE),
    ov!(b"AA2J", Eeprom, 0, 0x800052E),
    ov!(b"AA2E", Eeprom, 0, 0x800052E),
    ov!(b"AA2P", AutoDetect, 0, 0x800052E),
    ov!(b"A3AJ", Eeprom, 0, 0x8002B9C),
    ov!(b"A3AE", Eeprom, 0, 0x8002B9C),
    ov!(b"A3AP", Eeprom, 0, 0x8002B9C),
    ov!(b"AX4J", Flash1m, 0, 0x800072A),
    ov!(b"AX4E", Flash1m, 0, 0x800072A),
    ov!(b"AX4P", Flash1m, 0, 0x800072A),
    ov!(b"ALUE", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"ALUP", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"A2YE", ForceNone, 0, IDLE_LOOP_NONE),
    ov!(b"BUHJ", Eeprom, 0, IDLE_LOOP_NONE),
    ov!(b"RZWJ", Sram, HW_RUMBLE | HW_GYRO, IDLE_LOOP_NONE),
    ov!(b"RZWE", Sram, HW_RUMBLE | HW_GYRO, IDLE_LOOP_NONE),
    ov!(b"RZWP", Sram, HW_RUMBLE | HW_GYRO, IDLE_LOOP_NONE),
    ov!(b"KYGJ", Eeprom, HW_TILT, IDLE_LOOP_NONE),
    ov!(b"KYGE", Eeprom, HW_TILT, IDLE_LOOP_NONE),
    ov!(b"KYGP", Eeprom, HW_TILT, IDLE_LOOP_NONE),
    ov!(b"TCHK", Eeprom, 0, IDLE_LOOP_NONE),
];

/// A key/value configuration with sections, standing in for `struct Configuration`.
///
/// The empty section slice addresses the root table, matching the original's null section.
pub trait Config {
    /// Returns the value stored at `section`/`key`.
    fn get(&self, section: &[u8], key: &str) -> Option<&str>;
    /// Stores `value`, or removes the key when `value` is `None` (like `ConfigurationSetValue`
    /// with a null value). A missing section is not created for a removal.
    fn set(&mut self, section: &[u8], key: &str, value: Option<&str>);
    /// Removes `key` from `section` (`ConfigurationClearValue`).
    fn clear(&mut self, section: &[u8], key: &str) {
        self.set(section, key, None);
    }
    /// Stores a signed decimal value (`ConfigurationSetIntValue`).
    fn set_int(&mut self, section: &[u8], key: &str, value: i32) {
        let text = value.to_string();
        self.set(section, key, Some(&text));
    }
    /// Stores an unsigned decimal value (`ConfigurationSetUIntValue`).
    fn set_uint(&mut self, section: &[u8], key: &str, value: u32) {
        let text = value.to_string();
        self.set(section, key, Some(&text));
    }
}

/// The emulator core pieces `overrides.c` reaches into.
///
/// The `init_*` methods mirror `GBAHardwareInit*`/`GBACartEReaderInit`: each enables its device
/// bit in addition to resetting that device. [`Gba::clear_hardware`] mirrors
/// `GBAHardwareClear`, which resets the latch state and keeps only `HW_GB_PLAYER_DETECTION`.
pub trait Gba {
    /// Clears cartridge hardware (`GBAHardwareClear`).
    fn clear_hardware(&mut self);
    /// The current `gba->memory.hw.devices` mask.
    fn hardware_devices(&self) -> u32;
    /// Replaces `gba->memory.hw.devices`.
    fn set_hardware_devices(&mut self, devices: u32);
    /// `GBAHardwareInitRTC`.
    fn init_rtc(&mut self);
    /// `GBASavedataRTCRead` following an RTC init.
    fn rtc_read(&mut self);
    /// `GBAHardwareInitGyro`.
    fn init_gyro(&mut self);
    /// `GBAHardwareInitRumble`.
    fn init_rumble(&mut self);
    /// `GBAHardwareInitLight`.
    fn init_light(&mut self);
    /// `GBAHardwareInitTilt`.
    fn init_tilt(&mut self);
    /// `GBACartEReaderInit`.
    fn init_ereader(&mut self);
    /// `GBASavedataForceType`.
    fn force_savedata(&mut self, save_type: SaveType);
    /// Sets `gba->vbaBugCompat`.
    fn set_vba_bug_compat(&mut self, value: bool);
    /// Sets `gba->idleLoop`.
    fn set_idle_loop(&mut self, value: u32);
    /// Reads `gba->idleOptimization`.
    fn idle_optimization(&self) -> i32;
    /// Sets `gba->idleOptimization`.
    fn set_idle_optimization(&mut self, value: i32);
    /// Reads `gba->romCrc32`.
    fn rom_crc32(&self) -> u32;
    /// Reads `gba->memory.unl.type`.
    fn unl_cart_type(&self) -> UnlCartType;
    /// The ROM image, or `None` when `gba->memory.rom` is null. The cartridge header starts at
    /// offset zero, so game code bytes live at `0xAC`.
    fn rom(&self) -> Option<&[u8]>;
}

/// `[override.%c%c%c%c]`, byte for byte.
fn section_name(id: &[u8; 4]) -> [u8; 13] {
    let mut section = [0u8; 13];
    section[..9].copy_from_slice(b"override.");
    section[9..].copy_from_slice(id);
    section
}

/// `GBAOverrideFindConfig`: parses an `override.<ID>` section into `override_`.
///
/// Returns whether any recognised key was present. Unrecognised `savetype` spellings and values
/// that do not parse completely leave the corresponding field untouched, as in the original.
pub fn find_config(config: Option<&dyn Config>, override_: &mut Override) -> bool {
    let Some(config) = config else {
        return false;
    };
    let section = section_name(&override_.id);
    let mut found = false;

    if let Some(savetype) = config.get(&section, "savetype")
        && let Some(parsed) = SaveType::parse(savetype)
    {
        found = true;
        override_.save_type = parsed;
    }

    if let Some(hardware) = config.get(&section, "hardware")
        && let Some(parsed) = parse_c_unsigned(hardware, 0)
    {
        override_.hardware = (parsed as u32 as i32) & !HW_NO_OVERRIDE;
        found = true;
    }

    if let Some(idle_loop) = config.get(&section, "idleLoop")
        && let Some(parsed) = parse_c_unsigned(idle_loop, 16)
    {
        override_.idle_loop = parsed as u32;
        found = true;
    }

    found
}

/// `GBAOverrideFind`: resets the override defaults, looks the ID up in [`SHIPPED`], applies the
/// Classic NES Series fallback for IDs beginning with `F`, then layers `config` on top.
pub fn find(config: Option<&dyn Config>, override_: &mut Override) -> bool {
    override_.save_type = SaveType::AutoDetect;
    override_.hardware = HW_NO_OVERRIDE;
    override_.idle_loop = IDLE_LOOP_NONE;
    override_.vba_bug_compat = false;

    let mut found = false;
    for entry in SHIPPED {
        if entry.id == override_.id {
            *override_ = *entry;
            found = true;
            break;
        }
    }
    if !found && override_.id[0] == b'F' {
        // Classic NES Series
        override_.save_type = SaveType::Eeprom;
        found = true;
    }

    if config.is_some() {
        let config_found = find_config(config, override_);
        found = config_found || found;
    }
    found
}

/// `GBAOverrideSave`: writes the override into its `override.<ID>` section.
pub fn save(config: &mut dyn Config, override_: &Override) {
    let section = section_name(&override_.id);

    config.set(&section, "savetype", override_.save_type.ini_str());

    if override_.hardware != HW_NO_OVERRIDE {
        config.set_int(&section, "hardware", override_.hardware);
    } else {
        config.clear(&section, "hardware");
    }

    if override_.idle_loop != IDLE_LOOP_NONE {
        config.set_uint(&section, "idleLoop", override_.idle_loop);
    } else {
        config.clear(&section, "idleLoop");
    }
}

/// `GBAOverrideApply`: forces the save type, VBA compatibility, cartridge hardware and idle loop
/// settings onto the core.
pub fn apply(gba: &mut dyn Gba, override_: &Override) {
    if override_.save_type != SaveType::AutoDetect {
        gba.force_savedata(override_.save_type);
    }

    gba.set_vba_bug_compat(override_.vba_bug_compat);

    if override_.hardware != HW_NO_OVERRIDE {
        gba.clear_hardware();
        let devices = gba.hardware_devices();
        gba.set_hardware_devices(devices & !(HW_NO_OVERRIDE as u32));

        if override_.hardware & HW_RTC != 0 {
            gba.init_rtc();
            gba.rtc_read();
        }

        if override_.hardware & HW_GYRO != 0 {
            gba.init_gyro();
        }

        if override_.hardware & HW_RUMBLE != 0 {
            gba.init_rumble();
        }

        if override_.hardware & HW_LIGHT_SENSOR != 0 {
            gba.init_light();
        }

        if override_.hardware & HW_TILT != 0 {
            gba.init_tilt();
        }

        if override_.hardware & HW_EREADER != 0 {
            gba.init_ereader();
        }

        let devices = gba.hardware_devices();
        if override_.hardware & HW_GB_PLAYER_DETECTION != 0 {
            gba.set_hardware_devices(devices | HW_GB_PLAYER_DETECTION as u32);
        } else {
            gba.set_hardware_devices(devices & !(HW_GB_PLAYER_DETECTION as u32));
        }
    }

    if override_.idle_loop != IDLE_LOOP_NONE {
        gba.set_idle_loop(override_.idle_loop);
        if gba.idle_optimization() == IDLE_LOOP_DETECT {
            gba.set_idle_optimization(IDLE_LOOP_REMOVE);
        }
    }
}

/// ROM checksums of known unmodified Pokémon games, from `pokemonTable` in `overrides.c`.
static POKEMON_CRC32: &[u32] = &[
    // Emerald
    0x4881F3F8, 0x8C4D3108, 0x1F1C08FB, 0x34C9DF89, 0xA3FDCCB1, 0xA0AEC80A,
    // FireRed
    0x1A81EEDF, 0x3B2056E9, 0x5DC668F6, 0x73A72167, 0x84EE4776, 0x9F08064E, 0xBB640DF7, 0xDD88761C,
    // Ruby
    0x61641576, 0xAEAC73E6, 0xF0815EE7,
];

const RED_TITLE: &[u8] = b"pokemon red version\0";
const EMERALD_TITLE: &[u8] = b"pokemon emerald version\0";

/// `GBAOverrideApplyDefaults`: derives an override from the cartridge header and applies it.
///
/// Multi-carts are forced to SRAM. Pokémon ROM hacks (recognised by title or `AXVE`, but not by
/// a known ROM checksum) get FLASH1M + RTC + VBA bug compatibility, with configuration allowed
/// to override those defaults.
pub fn apply_defaults(gba: &mut dyn Gba, overrides: Option<&dyn Config>) {
    let mut override_ = Override {
        id: [0; 4],
        save_type: SaveType::ForceNone,
        hardware: 0,
        idle_loop: IDLE_LOOP_NONE,
        vba_bug_compat: false,
    };

    let Some(rom) = gba.rom() else {
        return;
    };
    if gba.unl_cart_type() == UnlCartType::Multicart {
        override_.save_type = SaveType::Sram;
        apply(gba, &override_);
        return;
    }

    let id = read_id(rom);
    override_.id = id;
    let is_pokemon = rom_starts_with(rom, 0x108, RED_TITLE)
        || rom_starts_with(rom, 0x108, EMERALD_TITLE)
        || id == *b"AXVE";

    let mut is_known_pokemon = false;
    if is_pokemon {
        let crc = gba.rom_crc32();
        for &known in POKEMON_CRC32 {
            if crc == known {
                is_known_pokemon = true;
                break;
            }
        }
    }

    if is_pokemon && !is_known_pokemon {
        // Enable FLASH1M and RTC on Pokémon ROM hacks
        override_.save_type = SaveType::Flash1m;
        override_.hardware = HW_RTC;
        override_.vba_bug_compat = true;
        // Allow overrides from config file but not from defaults
        find_config(overrides, &mut override_);
        apply(gba, &override_);
    } else if find(overrides, &mut override_) {
        apply(gba, &override_);
    }
}

/// Reads the four game code bytes at `cart->id` (offset `0xAC`).
fn read_id(rom: &[u8]) -> [u8; 4] {
    let mut id = [0u8; 4];
    for (i, byte) in id.iter_mut().enumerate() {
        *byte = rom.get(0xAC + i).copied().unwrap_or(0);
    }
    id
}

/// `strncmp(pattern, rom + offset, pattern.len()) == 0` over a byte slice.
fn rom_starts_with(rom: &[u8], offset: usize, pattern: &[u8]) -> bool {
    rom.get(offset..offset + pattern.len())
        .is_some_and(|bytes| bytes == pattern)
}

/// `isspace` in the C locale, as used by inih and `strtoul`.
fn is_c_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// The largest value the C `unsigned long` of the target build can hold.
///
/// mGBA is routinely built with MSVC, where `long` is 32-bit even on x64; elsewhere it is the
/// pointer width.
const C_ULONG_MAX: u64 = if cfg!(windows) || cfg!(target_pointer_width = "32") {
    u32::MAX as u64
} else {
    u64::MAX
};

fn digit_value(byte: u8) -> Option<u32> {
    match byte {
        b'0'..=b'9' => Some((byte - b'0') as u32),
        b'a'..=b'f' => Some((byte - b'a') as u32 + 10),
        b'A'..=b'F' => Some((byte - b'A') as u32 + 10),
        _ => None,
    }
}

/// Parses the leading number of `text` like `strtoul(text, &end, base)`.
///
/// Returns the value (saturated to [`C_ULONG_MAX`]) and the index where conversion stopped. When
/// no digits are present the original leaves `end` at the start of the string, so `(0, 0)` is
/// returned even if whitespace or a sign was skipped.
fn parse_strtoul(text: &str, base: u32) -> (u64, usize) {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && is_c_space(bytes[index]) {
        index += 1;
    }

    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        negative = bytes[index] == b'-';
        index += 1;
    }

    let has_prefix_digits = |start: usize| {
        start + 1 < bytes.len() && bytes[start] == b'0' && matches!(bytes[start + 1], b'x' | b'X')
    };
    let mut base = base;
    if base == 0 {
        if index < bytes.len() && bytes[index] == b'0' {
            if has_prefix_digits(index)
                && index + 2 < bytes.len()
                && digit_value(bytes[index + 2]).is_some()
            {
                base = 16;
                index += 2;
            } else {
                base = 8;
            }
        } else {
            base = 10;
        }
    } else if base == 16
        && has_prefix_digits(index)
        && index + 2 < bytes.len()
        && digit_value(bytes[index + 2]).is_some()
    {
        index += 2;
    }

    let digits_start = index;
    let mut value: u64 = 0;
    let mut overflow = false;
    while index < bytes.len() {
        let Some(digit) = digit_value(bytes[index]) else {
            break;
        };
        if digit >= base {
            break;
        }
        if !overflow {
            match value
                .checked_mul(base as u64)
                .and_then(|v| v.checked_add(digit as u64))
            {
                Some(next) if next <= C_ULONG_MAX => value = next,
                _ => {
                    overflow = true;
                    value = C_ULONG_MAX;
                }
            }
        }
        index += 1;
    }

    if index == digits_start {
        return (0, 0);
    }
    if negative {
        if overflow {
            (C_ULONG_MAX, index)
        } else {
            (value.wrapping_neg() & C_ULONG_MAX, index)
        }
    } else {
        (value, index)
    }
}

/// Parses a complete `strtoul` argument, failing when trailing characters remain.
///
/// An empty string parses as zero, matching the original's `end && !*end` check after `strtoul`.
fn parse_c_unsigned(text: &str, base: u32) -> Option<u64> {
    let (value, end) = parse_strtoul(text, base);
    if end == text.len() { Some(value) } else { None }
}

/// In-memory [`Config`] with an INI loader matching mGBA's inih configuration.
///
/// The parser reproduces the inih defaults mGBA builds with: `;`/`#` line comments, `;` inline
/// comments after whitespace, `=`/`:` separators, whitespace trimming, indented continuation
/// lines, a UTF-8 BOM on the first line, 199-byte read chunks, 127-byte section/key truncation,
/// and duplicate keys overwriting earlier values.
#[derive(Clone, Debug, Default)]
pub struct IniConfig {
    root: HashMap<String, String>,
    sections: HashMap<Vec<u8>, HashMap<String, String>>,
}

impl IniConfig {
    /// Creates an empty configuration.
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops every section and root key.
    pub fn clear(&mut self) {
        self.root.clear();
        self.sections.clear();
    }

    /// Loads `text` with the same clearing and error semantics as `ConfigurationReadVFile`.
    ///
    /// The configuration is cleared before parsing. `false` means at least one line was
    /// malformed; the keys parsed before and after the bad line are still present.
    pub fn parse(&mut self, text: &str) -> bool {
        self.clear();
        let bytes = text.as_bytes();
        let mut section: Vec<u8> = Vec::new();
        let mut prev_name: Vec<u8> = Vec::new();
        let mut error = false;
        let mut first_chunk = true;
        let mut position = 0;

        while position < bytes.len() {
            // VFileReadline: at most INI_MAX_LINE - 1 = 199 bytes, stopping after a newline.
            let limit = (position + 199).min(bytes.len());
            let mut end = position;
            while end < limit {
                let byte = bytes[end];
                end += 1;
                if byte == b'\n' {
                    break;
                }
            }
            let chunk = &bytes[position..end];
            position = end;

            // The C parser works on NUL-terminated lines.
            let chunk = match chunk.iter().position(|&byte| byte == 0) {
                Some(nul) => &chunk[..nul],
                None => chunk,
            };

            let mut line = chunk;
            if first_chunk && line.starts_with(&[0xEF, 0xBB, 0xBF]) {
                line = &line[3..];
            }
            first_chunk = false;

            let leading_whitespace = line.first().is_some_and(|&byte| is_c_space(byte));
            let start = line
                .iter()
                .position(|&byte| !is_c_space(byte))
                .unwrap_or(line.len());
            let mut end_trimmed = line.len();
            while end_trimmed > start && is_c_space(line[end_trimmed - 1]) {
                end_trimmed -= 1;
            }
            let content = &line[start..end_trimmed];

            if content.is_empty() {
                continue;
            }
            if matches!(content[0], b';' | b'#') {
                continue;
            }
            if !prev_name.is_empty() && leading_whitespace && !line.is_empty() {
                // Continuation of the previous key.
                self.insert(&section, &prev_name, content);
                continue;
            }
            if content[0] == b'[' {
                let stop = find_chars_or_comment(&content[1..], b"]");
                if stop < content.len() - 1 && content[1 + stop] == b']' {
                    section.clear();
                    let inner = &content[1..1 + stop];
                    let len = inner.len().min(127);
                    section.extend_from_slice(&inner[..len]);
                    prev_name.clear();
                } else {
                    error = true;
                }
                continue;
            }

            let stop = find_chars_or_comment(content, b"=:");
            if stop < content.len() && matches!(content[stop], b'=' | b':') {
                let mut name_end = stop;
                while name_end > 0 && is_c_space(content[name_end - 1]) {
                    name_end -= 1;
                }
                let name = &content[..name_end];
                let mut value = &content[stop + 1..];
                let comment = find_chars_or_comment(value, b"");
                value = &value[..comment];
                let value_start = value
                    .iter()
                    .position(|&byte| !is_c_space(byte))
                    .unwrap_or(value.len());
                let mut value_end = value.len();
                while value_end > value_start && is_c_space(value[value_end - 1]) {
                    value_end -= 1;
                }
                let value = &value[value_start..value_end];

                self.insert(&section, name, value);
                let len = name.len().min(127);
                prev_name.clear();
                prev_name.extend_from_slice(&name[..len]);
            } else {
                error = true;
            }
        }

        !error
    }

    fn insert(&mut self, section: &[u8], key: &[u8], value: &[u8]) {
        let key = String::from_utf8_lossy(key).into_owned();
        let value = String::from_utf8_lossy(value).into_owned();
        if section.is_empty() {
            self.root.insert(key, value);
        } else {
            self.sections
                .entry(section.to_vec())
                .or_default()
                .insert(key, value);
        }
    }
}

/// inih's `find_chars_or_comment`: stop at any byte in `chars`, or at an inline `;` that follows
/// whitespace. Returns the index of the stop byte, or the slice length.
fn find_chars_or_comment(bytes: &[u8], chars: &[u8]) -> usize {
    let mut was_space = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if chars.contains(&byte) {
            return index;
        }
        if was_space && byte == b';' {
            return index;
        }
        was_space = is_c_space(byte);
    }
    bytes.len()
}

impl Config for IniConfig {
    fn get(&self, section: &[u8], key: &str) -> Option<&str> {
        if section.is_empty() {
            self.root.get(key).map(String::as_str)
        } else {
            self.sections.get(section)?.get(key).map(String::as_str)
        }
    }

    fn set(&mut self, section: &[u8], key: &str, value: Option<&str>) {
        let Some(value) = value else {
            if section.is_empty() {
                self.root.remove(key);
            } else if let Some(section) = self.sections.get_mut(section) {
                section.remove(key);
            }
            return;
        };
        if section.is_empty() {
            self.root.insert(key.to_owned(), value.to_owned());
        } else {
            self.sections
                .entry(section.to_vec())
                .or_default()
                .insert(key.to_owned(), value.to_owned());
        }
    }
}
