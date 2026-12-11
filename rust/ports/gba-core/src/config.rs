//! Core options and the configuration table.
//!
//! `_GBACoreLoadConfig` reads the same keys from `struct mCoreConfig` and stores a copy of the
//! ones that must survive a config reload. The table itself is the ported
//! [`core_config::CoreConfig`]; this module only adds the subset of `mCoreOptions` the GBA core
//! consumes.

pub use core_config::CoreConfig;

/// The `struct mCoreOptions` fields the GBA core consults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreOptions {
    /// `opts.mute`.
    pub mute: bool,
    /// `opts.volume`, in `0..=0x100`.
    pub volume: i32,
    /// `opts.frameskip`; negative means automatic.
    pub frameskip: i32,
    /// `opts.useBios`: try the configured/detected BIOS image on reset.
    pub use_bios: bool,
    /// `opts.skipBios`: start at the cartridge entry point without running the BIOS.
    pub skip_bios: bool,
    /// `opts.bios`: explicit BIOS path.
    pub bios: Option<String>,
    /// `opts.volume` counterpart used by the frontend's audio stream.
    pub sample_rate: u32,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            mute: false,
            volume: 0x100,
            frameskip: 0,
            use_bios: false,
            skip_bios: false,
            bios: None,
            sample_rate: 0x8000,
        }
    }
}

impl CoreOptions {
    /// The master volume stored in `gba->audio.masterVolume`: zero while muted.
    #[must_use]
    pub const fn master_volume(&self) -> i32 {
        if self.mute { 0 } else { self.volume }
    }
}
