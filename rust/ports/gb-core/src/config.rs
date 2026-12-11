//! Core options and the configuration table.
//!
//! `_GBCoreLoadConfig` reads a fixed set of keys out of `struct mCoreConfig` and keeps a copy of
//! the ones that must survive a reload. The table itself is the ported
//! [`core_config::CoreConfig`]; this module adds the `gb_overrides::Config` view `GBOverrideFind`
//! needs and the option mapping.

pub use core_config::{CoreConfig, CoreOptions};

use gb_overrides::Config;

/// The `struct Configuration` view `GBOverrideFind` reads.
///
/// The C function receives the custom table of `core->config`
/// (`mCoreConfigGetOverridesConst`), so lookups only see the custom, port-section and root
/// values of a [`CoreConfig`] whose port is `gb`.
pub struct OverrideConfig<'a>(pub &'a CoreConfig);

impl Config for OverrideConfig<'_> {
    fn get(&self, section: &str, key: &str) -> Option<&str> {
        let table = self.0.configuration();
        table
            .get(Some(section), key)
            .or_else(|| table.get(None, key))
    }

    fn set(&mut self, _section: &str, _key: &str, _value: Option<&str>) {
        // `GBOverrideFind` only reads; the write side is `GBOverrideSave`.
    }
}
