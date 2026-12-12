//! Video recording through the ported FFmpeg feature (`feature-ffmpeg`).
//!
//! Frames are encoded losslessly with FFV1 in Matroska, a codec and container present in the
//! vendored LGPL SDK, with a fixed 1/60 second per-frame timestamp. Audio is not recorded: the
//! encoder's audio stream is disabled, matching the ported feature's deliberate omission (see
//! `feature-ffmpeg`'s crate documentation).
//!
//! The renderer packs pixels as `0x00BBGGRR`, which is FFmpeg's `RGB0` (`ColorFormat::Rgbx8`)
//! in memory order, so frames are handed to the encoder without a colour conversion. FFV1 has
//! no `RGB0` output choice and picks `bgr0`; the encoder's own swscale pass swaps the channels.
//! Stride padding is removed first so the input is a packed `width * 4` bytes per row.

use std::path::{Path, PathBuf};

use feature_ffmpeg::{ColorFormat, Encoder};

use crate::emulator::Emulator;

/// Frames per second written into the container, independent of the core's native rate.
pub const RECORDING_FPS: u32 = 60;

/// A recording in progress.
pub struct Recorder {
    encoder: Encoder,
    path: PathBuf,
    width: usize,
    height: usize,
    frame: Vec<u32>,
    pixels: Vec<u8>,
    frames: u64,
}

impl Recorder {
    /// Opens `path` and configures `codec`/`container` for `width`x`height` frames.
    pub fn start(
        path: PathBuf,
        width: usize,
        height: usize,
        container: &str,
        codec: &str,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("the renderer has no framebuffer to record".to_owned());
        }
        let mut encoder = Encoder::new();
        encoder
            .set_video(Some(codec), 0, 0)
            .map_err(|error| format!("cannot select the {codec} encoder: {error}"))?;
        encoder
            .set_audio(None, 0)
            .map_err(|error| format!("cannot disable audio: {error}"))?;
        encoder
            .set_container(Some(container))
            .map_err(|error| format!("cannot select the {container} container: {error}"))?;
        encoder
            .set_input_format(ColorFormat::Rgbx8)
            .map_err(|error| format!("cannot select the RGB0 input format: {error}"))?;
        let width = u32::try_from(width).map_err(|_| "the framebuffer is too wide".to_owned())?;
        let height = u32::try_from(height).map_err(|_| "the framebuffer is too tall".to_owned())?;
        encoder.set_dimensions(width, height);
        encoder
            .set_input_dimensions(width, height)
            .map_err(|error| format!("cannot set the recording dimensions: {error}"))?;
        encoder
            .set_input_frame_rate(1, RECORDING_FPS)
            .map_err(|error| format!("cannot set the recording frame rate: {error}"))?;
        encoder
            .open(&path)
            .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
        Ok(Self {
            encoder,
            path,
            width: width as usize,
            height: height as usize,
            frame: vec![0; width as usize * height as usize],
            pixels: Vec::with_capacity(width as usize * height as usize * 4),
            frames: 0,
        })
    }

    /// Encodes the machine's current framebuffer as the next 60 Hz frame.
    pub fn write_screen(&mut self, emulator: &Emulator) -> Result<(), String> {
        let (width, height) = emulator.screen_size();
        if (width, height) != (self.width, self.height) {
            return Err(format!(
                "the framebuffer changed from {}x{} to {width}x{height} while recording",
                self.width, self.height
            ));
        }
        if !emulator.copy_screen(&mut self.frame, width, height) {
            return Err("the renderer produced no framebuffer".to_owned());
        }
        self.pixels.clear();
        for &pixel in &self.frame {
            self.pixels.extend_from_slice(&pixel.to_le_bytes());
        }
        self.encoder
            .write_frame(&self.pixels, width * 4)
            .map_err(|error| format!("cannot encode recording frame {}: {error}", self.frames))?;
        self.frames += 1;
        Ok(())
    }

    /// Flushes the encoder and writes the container trailer.
    pub fn finish(mut self) -> Result<PathBuf, String> {
        self.encoder
            .close()
            .map_err(|error| format!("cannot finish {}: {error}", self.path.display()))?;
        Ok(self.path)
    }

    /// The file being written.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Frames encoded so far.
    #[must_use]
    pub const fn frames(&self) -> u64 {
        self.frames
    }
}
