//! The `mCoreFindVF`/`mCoreIsCompatible`/`mCoreCreate`/`mCoreFind` dispatch table.

use std::path::Path;

use mgba_util::vfs::VFile;

use crate::core::OsFile;
use crate::{Core, Platform};

/// One entry of the C `_filters` table.
///
/// The C table holds three function pointers (`filter`, `open`, `platform`); this trait is the
/// same triple with owned dispatch. `is_rom` must not consume the file.
pub trait CoreFilter {
    /// `_filters[].platform`.
    fn platform(&self) -> Platform;

    /// `_filters[].filter`.
    fn is_rom(&self, vf: &mut dyn VFile) -> bool;

    /// `_filters[].open`.
    fn create(&self) -> Box<dyn Core>;
}

/// The ordered filter table the core search functions walk.
///
/// The C build fills it at compile time with GBA then GB. The port leaves registration to the
/// frontend: the emulator cores are separate crates, so the crate that links them registers
/// their filters. Order matters exactly as in C: the first matching filter wins.
#[derive(Default)]
pub struct CoreRegistry {
    filters: Vec<Box<dyn CoreFilter>>,
}

impl CoreRegistry {
    /// An empty table.
    #[must_use]
    pub fn new() -> Self {
        Self {
            filters: Vec::new(),
        }
    }

    /// A table built from an ordered list of filters.
    #[must_use]
    pub fn with_filters(filters: Vec<Box<dyn CoreFilter>>) -> Self {
        Self { filters }
    }

    /// Appends a filter, after every filter registered before it.
    pub fn register(&mut self, filter: Box<dyn CoreFilter>) {
        self.filters.push(filter);
    }

    /// The registered filters, in dispatch order.
    #[must_use]
    pub fn filters(&self) -> &[Box<dyn CoreFilter>] {
        &self.filters
    }

    /// `mCoreFindVF`: the first filter that accepts `vf` creates a core.
    ///
    /// `MINIMAL_CORE` is compiled in, so the C video-logger fallback is not present.
    pub fn find_vf(&self, vf: &mut dyn VFile) -> Option<Box<dyn Core>> {
        for filter in &self.filters {
            if filter.is_rom(vf) {
                return Some(filter.create());
            }
        }
        None
    }

    /// `mCoreIsCompatible`: the platform of the first filter that accepts `vf`.
    pub fn is_compatible(&self, vf: &mut dyn VFile) -> Platform {
        for filter in &self.filters {
            if filter.is_rom(vf) {
                return filter.platform();
            }
        }
        Platform::None
    }

    /// `mCoreCreate`: the first filter with the requested platform creates a core.
    pub fn create(&self, platform: Platform) -> Option<Box<dyn Core>> {
        self.filters
            .iter()
            .find(|filter| filter.platform() == platform)
            .map(|filter| filter.create())
    }

    /// `mCoreFind`: opens `path` and dispatches on its contents.
    ///
    /// The C archive branch is behind `ENABLE_DIRECTORIES`, which is not part of this build;
    /// this is the `VFileOpen` arm.
    pub fn find_path(&self, path: impl AsRef<Path>) -> Option<Box<dyn Core>> {
        let mut file = OsFile::open_read(path.as_ref()).ok()?;
        self.find_vf(&mut file)
    }
}
