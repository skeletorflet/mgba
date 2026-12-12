//! GIF export, using the pure-Rust `gif` encoder.
//!
//! Frames are nearest-neighbour scaled by `scale` (1–4) and quantised to a fixed 3-3-2 palette.
//! No dithering is applied: each channel keeps its high bits, which is deterministic and keeps
//! the encoder a single pass over the framebuffer. The GIF delay is derived from the chosen
//! frame rate (5–30 fps). Recording runs independently of the optional FFmpeg recorder.

use std::borrow::Cow;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use eframe::egui;
use gif::{Encoder, Frame, Repeat};

use crate::emulator::Emulator;

/// Smallest and largest accepted export scale.
pub const MIN_SCALE: u32 = 1;
/// Largest accepted export scale.
pub const MAX_SCALE: u32 = 4;
/// Slowest accepted GIF frame rate.
pub const MIN_FPS: u32 = 5;
/// Fastest accepted GIF frame rate.
pub const MAX_FPS: u32 = 30;
/// The emulated frame rate the export cadence is measured against.
pub const SOURCE_FPS: u32 = 60;

/// A GIF recording in progress.
pub struct GifRecorder {
    encoder: Option<Encoder<BufWriter<File>>>,
    path: PathBuf,
    width: usize,
    height: usize,
    scale: u32,
    delay: u16,
    frame: Vec<u32>,
    indices: Vec<u8>,
    frames: u64,
}

impl GifRecorder {
    /// Starts a GIF at `path`, capturing the current framebuffer size.
    ///
    /// `scale` must be 1–4 and `fps` 5–30; both are clamped by the caller's UI, but invalid
    /// values are rejected here so the encoder never receives a nonsensical delay.
    pub fn start(
        path: PathBuf,
        width: usize,
        height: usize,
        scale: u32,
        fps: u32,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("the renderer has no framebuffer to export".to_owned());
        }
        if !(MIN_SCALE..=MAX_SCALE).contains(&scale) {
            return Err(format!("GIF scale must be {MIN_SCALE}–{MAX_SCALE}"));
        }
        if !(MIN_FPS..=MAX_FPS).contains(&fps) {
            return Err(format!("GIF frame rate must be {MIN_FPS}–{MAX_FPS} fps"));
        }
        let width = width
            .checked_mul(scale as usize)
            .ok_or_else(|| "the scaled framebuffer is too wide".to_owned())?;
        let height = height
            .checked_mul(scale as usize)
            .ok_or_else(|| "the scaled framebuffer is too tall".to_owned())?;
        if width > u16::MAX as usize || height > u16::MAX as usize {
            return Err("the scaled framebuffer does not fit a GIF".to_owned());
        }
        let file = File::create(&path)
            .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
        let writer = BufWriter::new(file);
        let mut encoder = Encoder::new(writer, width as u16, height as u16, &palette())
            .map_err(|error| format!("cannot start {}: {error}", path.display()))?;
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|error| format!("cannot configure {}: {error}", path.display()))?;
        let delay = u16::try_from(100 / fps).unwrap_or(2).max(2);
        Ok(Self {
            encoder: Some(encoder),
            path,
            width,
            height,
            scale,
            delay,
            frame: Vec::new(),
            indices: vec![0; width * height],
            frames: 0,
        })
    }

    /// Encodes the machine's current framebuffer as the next GIF frame.
    pub fn write_screen(&mut self, emulator: &Emulator) -> Result<(), String> {
        let (width, height) = emulator.screen_size();
        let source_width = width * self.scale as usize;
        let source_height = height * self.scale as usize;
        if (source_width, source_height) != (self.width, self.height) {
            return Err(format!(
                "the framebuffer scaled to {source_width}x{source_height} but the GIF is \
                 {}x{}",
                self.width, self.height
            ));
        }
        if self.frame.len() != width * height {
            self.frame.resize(width * height, 0);
        }
        if !emulator.copy_screen(&mut self.frame, width, height) {
            return Err("the renderer produced no framebuffer".to_owned());
        }
        let scale = self.scale as usize;
        for y in 0..height {
            let source_row = y * width;
            for x in 0..width {
                let pixel = self.frame[source_row + x];
                let index = quantise(pixel);
                let target_row = (y * scale) * self.width + x * scale;
                for dy in 0..scale {
                    let row = target_row + dy * self.width;
                    for dx in 0..scale {
                        self.indices[row + dx] = index;
                    }
                }
            }
        }
        let Some(encoder) = self.encoder.as_mut() else {
            return Err("the GIF is already finished".to_owned());
        };
        let frame = Frame {
            width: self.width as u16,
            height: self.height as u16,
            buffer: Cow::Borrowed(&self.indices),
            delay: self.delay,
            dispose: gif::DisposalMethod::Keep,
            ..Frame::default()
        };
        encoder
            .write_frame(&frame)
            .map_err(|error| format!("cannot encode GIF frame {}: {error}", self.frames))?;
        self.frames += 1;
        Ok(())
    }

    /// Writes the GIF trailer and returns the path.
    pub fn finish(mut self) -> Result<PathBuf, String> {
        if let Some(encoder) = self.encoder.take() {
            let mut writer = encoder
                .into_inner()
                .map_err(|error| format!("cannot finish {}: {error}", self.path.display()))?;
            writer
                .flush()
                .map_err(|error| format!("cannot finish {}: {error}", self.path.display()))?;
        }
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

    /// The export scale.
    #[must_use]
    pub const fn scale(&self) -> u32 {
        self.scale
    }
}

/// The fixed 3-3-2 palette: 256 RGB triples.
fn palette() -> Vec<u8> {
    let mut palette = Vec::with_capacity(256 * 3);
    for index in 0..256u32 {
        let red = index >> 5;
        let green = (index >> 2) & 0x7;
        let blue = index & 0x3;
        palette.push(((red * 255 + 3) / 7) as u8);
        palette.push(((green * 255 + 3) / 7) as u8);
        palette.push(((blue * 255 + 1) / 3) as u8);
    }
    palette
}

/// Truncates a `0x00BBGGRR` pixel to a 3-3-2 palette index (no dithering).
fn quantise(pixel: u32) -> u8 {
    let red = (pixel & 0xFF) >> 5;
    let green = ((pixel >> 8) & 0xFF) >> 5;
    let blue = ((pixel >> 16) & 0xFF) >> 6;
    ((red << 5) | (green << 2) | blue) as u8
}

/// The number of emulated frames between two exported GIF frames.
///
/// The cores run at 60 Hz; the GIF delay carries the requested playback rate, so exporting at
/// less than 60 fps skips frames rather than stretching each one.
#[must_use]
pub const fn frame_interval(fps: u32) -> u32 {
    if fps == 0 {
        1
    } else {
        SOURCE_FPS.div_ceil(fps)
    }
}

/// Draws the `Tools > Export GIF…` controls. Returns `None` while idle; `Some` when a new
/// recording should start or the current one should stop.
///
/// The options are edited in place so the application can persist them.
pub fn controls(
    ui: &mut egui::Ui,
    scale: &mut u32,
    fps: &mut u32,
    recording: Option<u64>,
) -> GifAction {
    let mut action = GifAction::None;
    ui.horizontal(|ui| {
        ui.label("Scale:");
        ui.add(egui::DragValue::new(scale).range(MIN_SCALE..=MAX_SCALE));
        ui.label("FPS:");
        ui.add(egui::DragValue::new(fps).range(MIN_FPS..=MAX_FPS));
        ui.label("Dither: off");
    });
    match recording {
        Some(frames) => {
            if ui.button("Stop GIF recording").clicked() {
                action = GifAction::Stop;
            }
            ui.small(format!("{frames} frame(s) encoded"));
        }
        None => {
            if ui.button("Start GIF recording…").clicked() {
                action = GifAction::Start;
            }
            ui.small("Writes a GIF next to the cartridge; scale 1–4, 5–30 fps, no dithering.");
        }
    }
    action
}

/// A choice made in the GIF controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GifAction {
    None,
    Start,
    Stop,
}

/// Smoke check: encode a short GIF from `frames` emulated frames and decode it back, checking
/// the header size and frame count.
pub fn smoke(rom: &Path, frames: u32) -> Result<(), String> {
    let mut emulator = Emulator::open_with_model(rom, None, None)?;
    let (width, height) = emulator.screen_size();
    let path =
        std::env::temp_dir().join(format!("mgba-ui-gif-{}-{}.gif", std::process::id(), frames));
    let scale = 2u32;
    let fps = 10u32;
    let mut recorder = GifRecorder::start(path.clone(), width, height, scale, fps)?;
    let encoded = frames.max(1);
    for _ in 0..encoded {
        emulator.run_frame();
        recorder.write_screen(&emulator)?;
    }
    let written = recorder.frames();
    recorder.finish()?;
    let bytes =
        std::fs::read(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if bytes.get(..6) != Some(b"GIF89a") {
        return Err("the GIF does not start with GIF89a".to_owned());
    }
    let file =
        File::open(&path).map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::Indexed);
    let mut decoder = options
        .read_info(std::io::BufReader::new(file))
        .map_err(|error| format!("cannot decode {}: {error}", path.display()))?;
    if decoder.width() as usize != width * scale as usize
        || decoder.height() as usize != height * scale as usize
    {
        return Err(format!(
            "the GIF header is {}x{}, expected {}x{}",
            decoder.width(),
            decoder.height(),
            width * scale as usize,
            height * scale as usize
        ));
    }
    let mut decoded = 0u64;
    while decoder
        .read_next_frame()
        .map_err(|error| format!("cannot decode {}: {error}", path.display()))?
        .is_some()
    {
        decoded += 1;
    }
    if written != u64::from(encoded) || decoded != written {
        return Err(format!(
            "GIF encoded {written} frames and decoded {decoded}, expected {encoded}"
        ));
    }
    println!(
        "gif: {}x{} at {fps} fps, {decoded} frames decode ok ({} bytes)",
        width * scale as usize,
        height * scale as usize,
        bytes.len()
    );
    let _ = std::fs::remove_file(&path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantises_without_dithering() {
        assert_eq!(quantise(0x00FF_FFFF), 0xFF);
        assert_eq!(quantise(0), 0);
        assert_eq!(quantise(0x00FF_0000), 0x03);
        assert_eq!(quantise(0x0000_FF00), 0x1C);
        assert_eq!(quantise(0x0000_00FF), 0xE0);
        // Adjacent colours in the same 3-3-2 bucket share an index.
        assert_eq!(quantise(0x0000_0001), quantise(0x0000_001F));
    }

    #[test]
    fn schedule_matches_requested_rate() {
        assert_eq!(frame_interval(60), 1);
        assert_eq!(frame_interval(30), 2);
        assert_eq!(frame_interval(20), 3);
        assert_eq!(frame_interval(5), 12);
        assert_eq!(frame_interval(7), 9);
    }
}
