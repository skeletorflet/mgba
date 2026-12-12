//! Debug video-log recording (`Tools > Record video log`).
//!
//! A `.mvl` file is the deterministic recording [`feature_video_log`] writes: a header with the
//! platform and channels, an initial savestate and one packet channel fed by a proxy renderer.
//! The session installs a logging proxy over whichever sink is active (software or OpenGL), so
//! the game keeps drawing while the recording captures every register/palette/OAM/VRAM write and
//! scanline. Stopping writes the footer and restores the plain sink.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use feature_video_log::{Core, LogContext, Logger, Platform};
use mgba_util::disk::DiskFile;
use mgba_util::vfs::{MemoryFile, VFile};

use crate::emulator::{Emulator, PlatformKind};

/// A running `.mvl` recording.
pub struct VideoLogRecorder {
    context: Option<LogContext>,
    path: PathBuf,
    frames: u32,
}

impl VideoLogRecorder {
    /// Starts recording `emulator` to `path`.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be created, the core does not expose a video-log
    /// channel, or the session cannot install its proxy renderer.
    pub fn start(emulator: &mut Emulator, path: PathBuf) -> Result<Self, String> {
        let platform = emulator.kind();
        let (context, logger) = {
            let mut adapter = RecorderCore { core: emulator };
            let mut context = LogContext::create(Some(&mut adapter));
            if !context.is_write() {
                let _ = context.destroy(None, false);
                return Err("the video-log context is read-only".to_owned());
            }
            if context.n_channels() == 0 {
                let _ = context.destroy(None, false);
                return Err("the core did not create a video-log channel".to_owned());
            }
            let memory = match platform {
                PlatformKind::Gba => (0x1_8000, 0x400, 0x400),
                PlatformKind::Gb => (0x2000, 0x100, 0),
            };
            let mut logger = Logger::renderer_create(false);
            logger.set_memory_sizes(memory.0, memory.1, memory.2);
            logger.renderer_init();
            if !logger.attach(&context, 0) {
                let _ = context.destroy(None, false);
                return Err("cannot attach the video-log channel".to_owned());
            }
            let logger = Rc::new(RefCell::new(logger));
            let file = DiskFile::create(&path)
                .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
            context.set_output(Box::new(file));
            context.set_compression(true);
            context.write_header(&adapter);
            (context, logger)
        };
        if !emulator.install_video_log(Rc::clone(&logger)) {
            let _ = context.destroy(None, true);
            return Err("cannot install the video-log renderer".to_owned());
        }
        Ok(Self {
            context: Some(context),
            path,
            frames: 0,
        })
    }

    /// Stops recording, writes the footer and restores the visible renderer.
    ///
    /// # Errors
    ///
    /// Returns an error when the log cannot be finalised or synchronized.
    pub fn stop(mut self, emulator: &mut Emulator) -> Result<(), String> {
        emulator.remove_video_log();
        let Some(context) = self.context.take() else {
            return Ok(());
        };
        let mut adapter = RecorderCore { core: emulator };
        let mut backing = context
            .destroy(Some(&mut adapter), false)
            .ok_or_else(|| format!("cannot finalise {}", self.path.display()))?;
        backing
            .sync()
            .map_err(|error| format!("cannot sync {}: {error}", self.path.display()))
    }

    /// The file being written.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Frames recorded so far.
    #[must_use]
    pub const fn frames(&self) -> u32 {
        self.frames
    }

    /// Notes that one emulated frame was presented.
    pub fn note_frame(&mut self) {
        self.frames = self.frames.wrapping_add(1);
    }
}

impl Drop for VideoLogRecorder {
    fn drop(&mut self) {
        if let Some(context) = self.context.take() {
            // A recording abandoned without `stop` still gets a valid footer.
            let _ = context.destroy(None, true);
        }
    }
}

/// The `feature_video_log::Core` view of the loaded machine.
struct RecorderCore<'a> {
    core: &'a mut Emulator,
}

impl Core for RecorderCore<'_> {
    fn platform(&self) -> Platform {
        match self.core.kind() {
            PlatformKind::Gba => Platform::Gba,
            PlatformKind::Gb => Platform::Gb,
        }
    }

    fn state_size(&self) -> usize {
        0
    }

    fn save_state(&mut self, vf: &mut dyn VFile) -> bool {
        vf.write(&self.core.save_state()).is_ok()
    }

    fn load_state(&mut self, _vf: &mut dyn VFile) -> bool {
        false
    }

    fn start_video_log(&mut self, context: &mut LogContext) {
        let _ = context.add_channel();
        self.core.start_video_log();
    }

    fn end_video_log(&mut self) {
        self.core.end_video_log();
    }
}

/// Smoke check: record a few frames for both platforms and verify the header/channel/footer.
pub fn smoke() -> Result<(), String> {
    for platform in [PlatformKind::Gba, PlatformKind::Gb] {
        let mut emulator = synthetic(platform);
        let path = std::env::temp_dir().join(format!(
            "mgba-ui-videolog-{}-{}.mvl",
            match platform {
                PlatformKind::Gba => "gba",
                PlatformKind::Gb => "gb",
            },
            std::process::id()
        ));
        let mut recorder = VideoLogRecorder::start(&mut emulator, path.clone())?;
        for _ in 0..3 {
            emulator.run_frame();
            recorder.note_frame();
        }
        let frames = recorder.frames();
        recorder.stop(&mut emulator)?;
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let _ = std::fs::remove_file(&path);
        verify(&bytes, platform, frames)?;
        println!(
            "video log: {} frames, {} bytes, one channel, footer ok",
            frames,
            bytes.len()
        );
    }
    Ok(())
}

fn verify(bytes: &[u8], platform: PlatformKind, frames: u32) -> Result<(), String> {
    if bytes.len() < 20 {
        return Err(format!("the video log is only {} bytes", bytes.len()));
    }
    if &bytes[0..4] != b"mVL\0" {
        return Err("the video log magic is wrong".to_owned());
    }
    let recorded = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes"));
    let expected = match platform {
        PlatformKind::Gba => 0,
        PlatformKind::Gb => 1,
    };
    if recorded != expected {
        return Err(format!(
            "the video log platform is {recorded}, expected {expected}"
        ));
    }
    let channels = u32::from_le_bytes(bytes[12..16].try_into().expect("4 bytes"));
    if channels != 1 {
        return Err(format!("the video log has {channels} channels"));
    }
    if frames == 0 {
        return Err("no frames were recorded".to_owned());
    }
    let footer = u32::from_le_bytes(
        bytes[bytes.len() - 16..bytes.len() - 12]
            .try_into()
            .expect("the footer block header is 16 bytes"),
    );
    if footer != feature_video_log::BLOCK_FOOTER {
        return Err(format!("the video log footer is {footer:#010X}"));
    }
    // Parse it back through the ported reader as well.
    let mut context = LogContext::create(None);
    if !context.load(Box::new(MemoryFile::from_bytes(bytes))) {
        return Err("the ported reader cannot load the recording".to_owned());
    }
    if context.n_channels() != 1 {
        return Err("the reader reports the wrong channel count".to_owned());
    }
    Ok(())
}

fn synthetic(platform: PlatformKind) -> Emulator {
    match platform {
        PlatformKind::Gba => {
            let mut rom = vec![0u8; 0x8000];
            rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
            rom[0xAC..0xB0].copy_from_slice(b"AGFE");
            rom[0xB2] = 0x96;
            Emulator::from_rom_with_model(rom, None, None).expect("synthetic GBA")
        }
        PlatformKind::Gb => {
            let mut rom = vec![0u8; 0x8000];
            rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
            rom[0x134..0x13C].copy_from_slice(b"SMOKEGB\0");
            Emulator::from_rom_with_model(rom, None, None).expect("synthetic GB")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_both_platforms() {
        for platform in [PlatformKind::Gba, PlatformKind::Gb] {
            let mut emulator = synthetic(platform);
            let path = std::env::temp_dir().join(format!(
                "mgba-ui-videolog-test-{}-{}.mvl",
                match platform {
                    PlatformKind::Gba => "gba",
                    PlatformKind::Gb => "gb",
                },
                std::process::id()
            ));
            let mut recorder = VideoLogRecorder::start(&mut emulator, path.clone()).expect("start");
            emulator.run_frame();
            recorder.note_frame();
            recorder.stop(&mut emulator).expect("stop");
            let bytes = std::fs::read(&path).expect("recording exists");
            let _ = std::fs::remove_file(&path);
            verify(&bytes, platform, 1).expect("valid recording");
        }
    }
}
