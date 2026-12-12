//! The screenshot preview window (`Tools > Screenshot`, F12).
//!
//! mGBA's Qt frontend opens an OSD preview of the last PNG. This frontend writes the same PNG
//! next to the cartridge, then decodes it back into [`Preview`] so the window shows exactly the
//! bytes that reached disk; "Save as…" copies that file to a new path. Decoding through the
//! `png` crate keeps the window and the smoke check on the same code path.

use std::path::{Path, PathBuf};

use eframe::egui;

/// A decoded screenshot plus its lazily uploaded texture.
pub struct Preview {
    path: PathBuf,
    width: usize,
    height: usize,
    pixels: Vec<u32>,
    texture: Option<egui::TextureHandle>,
}

impl Preview {
    /// Decodes the PNG at `path` into the framebuffer word layout (`0x00BBGGRR`).
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let decoder = png::Decoder::new(std::io::BufReader::new(file));
        let mut reader = decoder
            .read_info()
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| format!("{} is too large to decode", path.display()))?;
        let mut buffer = vec![0u8; size];
        let info = reader
            .next_frame(&mut buffer)
            .map_err(|error| format!("cannot decode {}: {error}", path.display()))?;
        let width = info.width as usize;
        let height = info.height as usize;
        let used = info.buffer_size();
        let pixels: Vec<u32> = match info.color_type {
            png::ColorType::Rgb => buffer[..used]
                .chunks(3)
                .map(|rgb| u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16))
                .collect(),
            png::ColorType::Rgba => buffer[..used]
                .chunks(4)
                .map(|rgba| {
                    u32::from(rgba[0]) | (u32::from(rgba[1]) << 8) | (u32::from(rgba[2]) << 16)
                })
                .collect(),
            other => {
                return Err(format!(
                    "{} uses unsupported colour type {other:?}",
                    path.display()
                ));
            }
        };
        if pixels.len() != width * height {
            return Err(format!(
                "{} decoded {} pixels, expected {width}x{height}",
                path.display(),
                pixels.len()
            ));
        }
        Ok(Self {
            path: path.to_path_buf(),
            width,
            height,
            pixels,
            texture: None,
        })
    }

    /// The file this preview was decoded from.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The decoded framebuffer size.
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// The decoded pixels, in the cores' `0x00BBGGRR` layout.
    #[must_use]
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// Uploads the pixels once and returns the texture for the preview window.
    pub fn texture(&mut self, ctx: &egui::Context) -> &egui::TextureHandle {
        if self.texture.is_none() {
            let colors = self
                .pixels
                .iter()
                .map(|&pixel| {
                    egui::Color32::from_rgb(
                        (pixel & 0xFF) as u8,
                        ((pixel >> 8) & 0xFF) as u8,
                        ((pixel >> 16) & 0xFF) as u8,
                    )
                })
                .collect();
            let image = egui::ColorImage::new([self.width, self.height], colors);
            self.texture =
                Some(ctx.load_texture("screenshot-preview", image, egui::TextureOptions::NEAREST));
        }
        self.texture
            .as_ref()
            .expect("the preview texture is created above")
    }

    /// Copies the PNG to `target`, refusing to copy a file onto itself.
    pub fn save_as(&self, target: &Path) -> Result<(), String> {
        if target == self.path {
            return Ok(());
        }
        std::fs::copy(&self.path, target)
            .map(|_| ())
            .map_err(|error| format!("cannot write {}: {error}", target.display()))
    }
}

/// Runs the screenshot-preview smoke check: write a PNG, decode it back, compare pixels and
/// copy it through "Save as…".
pub fn smoke() -> Result<(), String> {
    const WIDTH: usize = 24;
    const HEIGHT: usize = 16;
    let frame: Vec<u32> = (0..WIDTH * HEIGHT)
        .map(|index| {
            let x = (index % WIDTH) as u32;
            let y = (index / WIDTH) as u32;
            ((x * 9) & 0xFF) | (((y * 11) & 0xFF) << 8) | ((((x + y) * 5) & 0xFF) << 16)
        })
        .collect();
    let path = temp_path("png");
    crate::emulator::write_png(&path, &frame, WIDTH, HEIGHT)?;
    let preview = Preview::load(&path);
    let copy = temp_path("copy.png");
    let result = (|| {
        let preview = preview?;
        if preview.size() != (WIDTH, HEIGHT) {
            return Err(format!(
                "the preview decoded {:?} instead of {WIDTH}x{HEIGHT}",
                preview.size()
            ));
        }
        if preview.pixels() != frame.as_slice() {
            return Err("the preview pixels differ from the frame that was written".to_owned());
        }
        preview.save_as(&copy)?;
        let written = std::fs::read(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let saved = std::fs::read(&copy)
            .map_err(|error| format!("cannot read {}: {error}", copy.display()))?;
        if written != saved {
            return Err("Save as… did not copy the PNG byte for byte".to_owned());
        }
        println!(
            "screenshot preview: {WIDTH}x{HEIGHT} PNG decoded, save-as copied {} bytes",
            saved.len()
        );
        Ok(())
    })();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&copy);
    result
}

/// A unique temp path for the smoke check.
fn temp_path(extension: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    std::env::temp_dir().join(format!(
        "mgba-ui-preview-{}-{stamp}.{extension}",
        std::process::id()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_copies_a_written_png() {
        let frame: Vec<u32> = (0..6 * 4)
            .map(|index| (index * 3) | (((index * 5) & 0xFF) << 8))
            .collect();
        let path = temp_path("png");
        crate::emulator::write_png(&path, &frame, 6, 4).expect("write the test PNG");
        let preview = Preview::load(&path).expect("decode the test PNG");
        assert_eq!(preview.size(), (6, 4));
        assert_eq!(preview.pixels(), frame.as_slice());
        let target = temp_path("copy.png");
        preview.save_as(&target).expect("copy the test PNG");
        assert_eq!(
            std::fs::read(&path).expect("read the source"),
            std::fs::read(&target).expect("read the copy")
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&target);
    }
}
