//! Save-game file handling: the normal `.sav`, alternate saves and temporary mode.
//!
//! [`SaveGame`] owns the write target and the last bytes written to it. Loading an alternate
//! `.sav` swaps the target without resetting the machine; temporary mode suppresses both reads
//! and writes so the medium only lives in the cartridge until the mode is cleared.

use std::path::{Path, PathBuf};

use crate::emulator::Emulator;

/// The outcome of a save-file read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded {
    /// Temporary mode is active; the file was not touched.
    Temporary,
    /// No write target is configured.
    NoPath,
    /// The file does not exist yet (the machine still gets an empty medium).
    Missing,
    /// The bytes were installed into the cartridge's medium.
    Installed {
        /// File that was read.
        path: PathBuf,
        /// Number of bytes read.
        bytes: usize,
    },
    /// The file existed but the core refused it.
    Rejected {
        /// File that was read.
        path: PathBuf,
        /// Number of bytes read.
        bytes: usize,
    },
    /// The file could not be read.
    Error(String),
}

/// The outcome of flushing the medium to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Persisted {
    /// Temporary mode is active, or no target is configured.
    Skipped,
    /// The file already holds these bytes.
    Unchanged,
    /// The file was written.
    Written {
        /// File that was written.
        path: PathBuf,
        /// Number of bytes written.
        bytes: usize,
    },
    /// Writing failed (the error is user-facing).
    Error(String),
}

/// The save medium's file state.
#[derive(Debug, Default)]
pub struct SaveGame {
    path: Option<PathBuf>,
    last: Option<Vec<u8>>,
    temporary: bool,
}

impl SaveGame {
    /// The current write target, if any.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Sets the write target and forgets the last written bytes.
    pub fn set_path(&mut self, path: Option<PathBuf>) {
        self.path = path;
        self.last = None;
    }

    /// Whether temporary mode is active.
    #[must_use]
    pub const fn is_temporary(&self) -> bool {
        self.temporary
    }

    /// The bytes last written to, or read from, the target.
    #[must_use]
    pub fn last(&self) -> Option<&[u8]> {
        self.last.as_deref()
    }

    /// Enters or leaves temporary mode.
    ///
    /// The caller flushes before entering; leaving does not read the file by itself.
    pub fn set_temporary(&mut self, temporary: bool) {
        self.temporary = temporary;
        if temporary {
            self.last = None;
        }
    }

    /// Reads the current target into the machine.
    pub fn load(&mut self, emulator: &mut Emulator) -> Loaded {
        if self.temporary {
            return Loaded::Temporary;
        }
        let Some(path) = self.path.clone() else {
            return Loaded::NoPath;
        };
        self.load_from(emulator, path)
    }

    /// Installs `path` into the machine and makes it the future write target.
    ///
    /// This never resets the machine, so it is safe while the game is running.
    pub fn load_from(&mut self, emulator: &mut Emulator, path: PathBuf) -> Loaded {
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
            Err(error) => return Loaded::Error(format!("cannot read {}: {error}", path.display())),
        };
        if emulator.load_save_media(&data) {
            self.path = Some(path.clone());
            self.last = Some(data.clone());
            Loaded::Installed {
                path,
                bytes: data.len(),
            }
        } else {
            Loaded::Rejected {
                path,
                bytes: data.len(),
            }
        }
    }

    /// Writes the medium when it changed, unless temporary mode is active.
    pub fn persist(&mut self, emulator: &mut Emulator) -> Persisted {
        if self.temporary {
            return Persisted::Skipped;
        }
        let Some(path) = self.path.clone() else {
            return Persisted::Skipped;
        };
        let Some(bytes) = emulator.save_media() else {
            return Persisted::Skipped;
        };
        if self.last.as_deref() == Some(bytes.as_slice()) {
            return Persisted::Unchanged;
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            return Persisted::Error(format!("cannot create {}: {error}", parent.display()));
        }
        match std::fs::write(&path, &bytes) {
            Ok(()) => {
                self.last = Some(bytes.clone());
                Persisted::Written {
                    path,
                    bytes: bytes.len(),
                }
            }
            Err(error) => Persisted::Error(format!("cannot write {}: {error}", path.display())),
        }
    }
}

/// Smoke check: alternate load without reset, temporary mode's no-I/O rule, restoration.
///
/// The caller supplies a live machine; the check leaves it restored to the bytes it started
/// with and removes its temporary files.
pub fn smoke(emulator: &mut Emulator) -> Result<(), String> {
    let bytes = match emulator.save_media() {
        Some(bytes) => Some(bytes),
        None if emulator.ensure_save_media() => emulator.save_media(),
        None => None,
    };
    let Some(bytes) = bytes else {
        return Err("the core exposed no save media for the save-mode check".to_owned());
    };
    if bytes.is_empty() {
        return Err("the save media is empty".to_owned());
    }
    let directory = std::env::temp_dir();
    let base = format!("mgba-ui-save-mode-{}", std::process::id());
    let normal = directory.join(format!("{base}-normal.sav"));
    let alternate = directory.join(format!("{base}-alternate.sav"));
    std::fs::write(&normal, &bytes)
        .map_err(|error| format!("cannot write {}: {error}", normal.display()))?;
    // An alternate save with a byte flipped, the same length.
    let mut changed = bytes.clone();
    changed[0] ^= 0xFF;
    std::fs::write(&alternate, &changed)
        .map_err(|error| format!("cannot write {}: {error}", alternate.display()))?;

    let frame = emulator.frame_counter();
    let mut game = SaveGame::default();
    game.set_path(Some(normal.clone()));
    let loaded = game.load(emulator);
    if !matches!(loaded, Loaded::Installed { .. }) {
        return Err(format!("the normal save did not load: {loaded:?}"));
    }
    let alternate_loaded = game.load_from(emulator, alternate.clone());
    if !matches!(alternate_loaded, Loaded::Installed { .. }) {
        return Err(format!(
            "the alternate save did not load: {alternate_loaded:?}"
        ));
    }
    if emulator.frame_counter() != frame {
        return Err("loading an alternate save reset the machine".to_owned());
    }
    if emulator.save_media().as_deref() != Some(changed.as_slice()) {
        return Err("the alternate save bytes did not reach the cartridge".to_owned());
    }
    if game.path() != Some(alternate.as_path()) {
        return Err("the alternate save did not become the write target".to_owned());
    }
    if game.last() != Some(changed.as_slice()) {
        return Err("the save mode did not remember the loaded bytes".to_owned());
    }

    // Temporary mode: writes must be skipped and the file must stay as it was.
    game.set_temporary(true);
    let flushed = game.persist(emulator);
    if flushed != Persisted::Skipped {
        return Err(format!("temporary mode wrote the save: {flushed:?}"));
    }
    let on_disk = std::fs::read(&alternate)
        .map_err(|error| format!("cannot read {}: {error}", alternate.display()))?;
    if on_disk != changed {
        return Err("temporary mode modified the save file".to_owned());
    }
    if game.load(emulator) != Loaded::Temporary {
        return Err("temporary mode still read the save file".to_owned());
    }

    // Clearing temporary mode reloads the file's bytes (discarding the in-memory changes).
    game.set_temporary(false);
    let restored = game.load(emulator);
    if !matches!(restored, Loaded::Installed { .. }) {
        return Err(format!(
            "clearing temporary save did not reload: {restored:?}"
        ));
    }
    if emulator.save_media().as_deref() != Some(changed.as_slice()) {
        return Err("clearing temporary save did not restore the file's medium".to_owned());
    }
    if let Persisted::Error(message) = game.persist(emulator) {
        return Err(message);
    }

    // Restore the original medium so the rest of the smoke run sees the same bytes.
    if !emulator.load_save_media(&bytes) {
        return Err("the core rejected the original save media".to_owned());
    }
    let _ = std::fs::remove_file(&normal);
    let _ = std::fs::remove_file(&alternate);
    println!(
        "save modes: alternate .sav loaded with no reset, temporary mode skipped I/O, \
         clearing restored file {} ({} bytes)",
        alternate.display(),
        changed.len()
    );
    Ok(())
}
