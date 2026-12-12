//! Pocket Cam frames (`File > Load camera image…`).
//!
//! The Game Boy camera mapper samples a 128x112 colour frame through
//! [`gb_machine::GbSystem::set_camera_image`]. Images are decoded through the ported
//! `util-image` helpers (PNG) or a small uncompressed BMP reader, converted to the
//! little-endian `Xrgb8` layout the mapper consumes and scaled with nearest-neighbour sampling.
//! The decoded frame is kept for the preview window, which shows exactly what the game sees.

use std::path::{Path, PathBuf};

use eframe::egui;
use util_image::{ColorFormat, Image};

use crate::emulator::Emulator;
use crate::video_view::Rendered;

/// `GBCAM_WIDTH`.
pub const CAMERA_WIDTH: usize = 128;
/// `GBCAM_HEIGHT`.
pub const CAMERA_HEIGHT: usize = 112;

/// A decoded camera frame ready for [`gb_machine::GbSystem::set_camera_image`].
pub struct LoadedCamera {
    /// Pixels in `gb_machine::ColorFormat::Xrgb8` (`B, G, R, X` bytes).
    pub data: Vec<u8>,
    /// Pixel stride, in pixels (always [`CAMERA_WIDTH`]).
    pub stride: usize,
    /// The colour layout of `data`.
    pub format: gb_machine::ColorFormat,
    /// The same frame as RGBA for the preview window.
    pub preview: Rendered,
}

/// Reads a PNG or uncompressed BMP and converts it to a 128x112 camera frame.
pub fn load(path: &Path) -> Result<LoadedCamera, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let image = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Image::from_png_bytes(&bytes)
            .ok_or_else(|| format!("cannot decode PNG {}", path.display()))?
    } else if bytes.starts_with(b"BM") {
        decode_bmp(&bytes)?
    } else {
        return Err(format!("{} is not a PNG or BMP image", path.display()));
    };
    let source = image
        .convert_to_format(ColorFormat::Xrgb8)
        .ok_or_else(|| format!("cannot convert {} to Xrgb8", path.display()))?;
    Ok(from_xrgb8(&source))
}

/// Scales a decoded `Xrgb8` image to the Pocket Cam's frame size.
fn from_xrgb8(source: &Image) -> LoadedCamera {
    let width = source.width() as usize;
    let height = source.height() as usize;
    let src = source.data();
    let mut data = vec![0u8; CAMERA_WIDTH * CAMERA_HEIGHT * 4];
    let mut rgba = vec![0u8; CAMERA_WIDTH * CAMERA_HEIGHT * 4];
    for y in 0..CAMERA_HEIGHT {
        let src_y = (y * height / CAMERA_HEIGHT).min(height.saturating_sub(1));
        for x in 0..CAMERA_WIDTH {
            let src_x = (x * width / CAMERA_WIDTH).min(width.saturating_sub(1));
            let source_offset = (src_y * width + src_x) * 4;
            let target = (y * CAMERA_WIDTH + x) * 4;
            if let Some(pixel) = src.get(source_offset..source_offset + 4) {
                data[target..target + 4].copy_from_slice(pixel);
                rgba[target] = pixel[2];
                rgba[target + 1] = pixel[1];
                rgba[target + 2] = pixel[0];
                rgba[target + 3] = 0xFF;
            }
        }
    }
    LoadedCamera {
        data,
        stride: CAMERA_WIDTH,
        format: gb_machine::ColorFormat::Xrgb8,
        preview: Rendered {
            width: CAMERA_WIDTH as u32,
            height: CAMERA_HEIGHT as u32,
            rgba,
        },
    }
}

/// Decodes an uncompressed 24- or 32-bit BMP into an `Rgba8` image.
fn decode_bmp(bytes: &[u8]) -> Result<Image, String> {
    if bytes.len() < 54 {
        return Err("the BMP header is truncated".to_owned());
    }
    let pixel_offset = usize::try_from(read_u32(bytes, 10)).unwrap_or(0);
    let dib_size = read_u32(bytes, 14);
    if dib_size < 40 {
        return Err(format!("unsupported BMP header size {dib_size}"));
    }
    let width = read_i32(bytes, 18);
    let height = read_i32(bytes, 22);
    let bits = read_u16(bytes, 28);
    let compression = read_u32(bytes, 30);
    if width <= 0 || height == 0 {
        return Err(format!("invalid BMP dimensions {width}x{height}"));
    }
    if !matches!(bits, 24 | 32) {
        return Err(format!("unsupported BMP bit depth {bits} (use 24 or 32)"));
    }
    if compression != 0 {
        return Err(format!(
            "compressed BMP images are not supported (compression {compression})"
        ));
    }
    let width = width as usize;
    let top_down = height < 0;
    let height = height.unsigned_abs() as usize;
    let row = (width * bits as usize).div_ceil(32) * 4;
    let end = pixel_offset
        .checked_add(row * height)
        .ok_or_else(|| "BMP dimensions overflow".to_owned())?;
    if end > bytes.len() {
        return Err(format!(
            "the BMP pixel data ends at {end}, past the {} byte file",
            bytes.len()
        ));
    }
    let mut rgba = vec![0u8; width * height * 4];
    for y in 0..height {
        let source_y = if top_down { y } else { height - 1 - y };
        let line = pixel_offset + source_y * row;
        for x in 0..width {
            let pixel = line + x * (bits as usize / 8);
            let target = (y * width + x) * 4;
            let Some(source) = bytes.get(pixel..pixel + (bits as usize / 8)) else {
                continue;
            };
            rgba[target] = source[2];
            rgba[target + 1] = source[1];
            rgba[target + 2] = source[0];
            rgba[target + 3] = 0xFF;
        }
    }
    Image::from_const_buffer(
        width as u32,
        height as u32,
        width as u32,
        ColorFormat::Rgba8,
        &rgba,
    )
    .ok_or_else(|| "cannot allocate the BMP image".to_owned())
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    bytes
        .get(offset..offset + 2)
        .and_then(|slice| slice.try_into().ok())
        .map_or(0, u16::from_le_bytes)
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    bytes
        .get(offset..offset + 4)
        .and_then(|slice| slice.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

fn read_i32(bytes: &[u8], offset: usize) -> i32 {
    read_u32(bytes, offset) as i32
}

/// Applies a decoded frame to a Game Boy machine.
pub fn apply(emulator: &mut Emulator, loaded: &LoadedCamera) -> bool {
    emulator.set_camera_image(
        loaded.data.clone(),
        loaded.stride,
        loaded.format,
        CAMERA_WIDTH as u32,
        CAMERA_HEIGHT as u32,
    )
}

/// What the camera window asked the application to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraCommand {
    /// Nothing this pass.
    #[default]
    None,
    /// Open the file picker.
    Load,
    /// Remove the injected frame.
    Clear,
}

/// `File > Load camera image…` and the loaded-frame preview.
#[derive(Default)]
pub struct CameraPanel {
    /// Whether the window is open.
    pub open: bool,
    path: Option<PathBuf>,
    preview: Option<Rendered>,
    texture: Option<egui::TextureHandle>,
    status: String,
}

impl CameraPanel {
    /// Records a successfully loaded frame for the preview.
    pub fn set_loaded(&mut self, path: PathBuf, loaded: &LoadedCamera) {
        self.status = format!(
            "{}: {}x{} -> {}x{}",
            path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned()
            ),
            loaded.preview.width,
            loaded.preview.height,
            CAMERA_WIDTH,
            CAMERA_HEIGHT
        );
        self.path = Some(path);
        self.preview = Some(loaded.preview.clone());
        self.texture = None;
    }

    /// Forgets the injected frame.
    pub fn clear(&mut self) {
        self.path = None;
        self.preview = None;
        self.texture = None;
        self.status = "no camera image".to_owned();
    }

    /// Whether a frame is installed.
    #[must_use]
    pub fn has_frame(&self) -> bool {
        self.preview.is_some()
    }

    /// Draws the window.
    pub fn window(&mut self, ctx: &egui::Context, loaded: bool) -> CameraCommand {
        let mut command = CameraCommand::None;
        let mut open = self.open;
        egui::Window::new("Camera image")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(loaded, egui::Button::new("Load image…"))
                        .on_disabled_hover_text("open a Game Boy ROM first")
                        .clicked()
                    {
                        command = CameraCommand::Load;
                    }
                    if ui
                        .add_enabled(self.preview.is_some(), egui::Button::new("Clear"))
                        .clicked()
                    {
                        command = CameraCommand::Clear;
                    }
                    if let Some(path) = self.path.as_deref() {
                        ui.small(path.display().to_string());
                    }
                });
                if !self.status.is_empty() {
                    ui.label(&self.status);
                }
                if let Some(preview) = self.preview.as_ref() {
                    if self.texture.is_none() {
                        self.texture = Some(ctx.load_texture(
                            "camera-frame",
                            preview.color_image(),
                            egui::TextureOptions::NEAREST,
                        ));
                    }
                    if let Some(texture) = self.texture.as_ref() {
                        ui.add(
                            egui::Image::new(texture)
                                .max_size(egui::vec2(
                                    preview.width as f32 * 3.0,
                                    preview.height as f32 * 3.0,
                                ))
                                .texture_options(egui::TextureOptions::NEAREST),
                        );
                    }
                    ui.small("The Pocket Cam samples this frame at 128x112.");
                } else {
                    ui.label("No image loaded.");
                }
                ui.separator();
                ui.small("PNG and uncompressed 24/32-bit BMP images are accepted.");
            });
        self.open = open;
        command
    }
}

/// Smoke check: decode an image, install it on a synthetic Game Boy and clear it.
pub fn smoke() -> Result<(), String> {
    let mut rom = vec![0u8; 0x8000];
    rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
    rom[0x134..0x13C].copy_from_slice(b"SMOKEGB\0");
    let mut emulator = crate::emulator::Emulator::from_rom_with_model(rom, None, None)?;
    let mut image = Image::new(4, 4, ColorFormat::Rgba8)
        .ok_or_else(|| "cannot allocate the test image".to_owned())?;
    for (index, pixel) in image
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        pixel[0] = (index * 16) as u8;
        pixel[1] = 0x40;
        pixel[2] = 0x80;
        pixel[3] = 0xFF;
    }
    let path = std::env::temp_dir().join(format!("mgba-ui-camera-{}.png", std::process::id()));
    if !image.save(&path, "png") {
        return Err(format!("cannot write {}", path.display()));
    }
    let loaded = load(&path)?;
    let _ = std::fs::remove_file(&path);
    if loaded.data.len() != CAMERA_WIDTH * CAMERA_HEIGHT * 4 {
        return Err("the camera frame has the wrong size".to_owned());
    }
    if !apply(&mut emulator, &loaded) {
        return Err("the Game Boy session rejected the camera frame".to_owned());
    }
    let (width, height, stride, format) = emulator
        .camera_frame()
        .ok_or_else(|| "the camera frame is not installed".to_owned())?;
    if width != CAMERA_WIDTH as u32
        || height != CAMERA_HEIGHT as u32
        || stride != CAMERA_WIDTH
        || format != gb_machine::ColorFormat::Xrgb8
    {
        return Err(format!(
            "the camera frame is {width}x{height}/{stride}/{format:?}"
        ));
    }
    if emulator
        .camera_data()
        .is_none_or(|data| data.len() != CAMERA_WIDTH * CAMERA_HEIGHT * 4)
    {
        return Err("the camera pixel data is missing".to_owned());
    }
    if !emulator.clear_camera_image() || emulator.camera_frame().is_some() {
        return Err("the camera frame did not clear".to_owned());
    }
    println!(
        "camera: PNG decoded, scaled to {}x{}, installed and cleared",
        CAMERA_WIDTH, CAMERA_HEIGHT
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp(width: usize, height: usize, bpp: u16, pixels: &[[u8; 3]]) -> Vec<u8> {
        assert_eq!(pixels.len(), width * height);
        let row_bytes = (width * bpp as usize).div_ceil(32) * 4;
        let data_size = row_bytes * height;
        let offset = 54u32;
        let mut bytes = Vec::with_capacity(offset as usize + data_size);
        bytes.extend_from_slice(b"BM");
        bytes.extend_from_slice(&((offset as usize + data_size) as u32).to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&offset.to_le_bytes());
        bytes.extend_from_slice(&40u32.to_le_bytes());
        bytes.extend_from_slice(&(width as i32).to_le_bytes());
        bytes.extend_from_slice(&(height as i32).to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&bpp.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&(data_size as u32).to_le_bytes());
        bytes.extend_from_slice(&[0; 16]);
        // BMP rows are bottom-up.
        for y in (0..height).rev() {
            let mut written = 0;
            for x in 0..width {
                let pixel = pixels[y * width + x];
                bytes.push(pixel[2]);
                bytes.push(pixel[1]);
                bytes.push(pixel[0]);
                if bpp == 32 {
                    bytes.push(0);
                }
                written += bpp as usize / 8;
            }
            while written < row_bytes {
                bytes.push(0);
                written += 1;
            }
        }
        bytes
    }

    #[test]
    fn decodes_bmp_and_scales_to_the_camera() {
        let pixels = [[255u8, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
        let bytes = bmp(2, 2, 24, &pixels);
        let image = decode_bmp(&bytes).expect("BMP decodes");
        assert_eq!((image.width(), image.height()), (2, 2));
        assert_eq!(image.get_pixel(0, 0) & 0xFFFFFF, 0xFF0000);
        let camera = from_xrgb8(&image.convert_to_format(ColorFormat::Xrgb8).unwrap());
        assert_eq!(camera.data.len(), CAMERA_WIDTH * CAMERA_HEIGHT * 4);
        assert_eq!(camera.stride, CAMERA_WIDTH);
        assert_eq!(camera.preview.rgba.len(), CAMERA_WIDTH * CAMERA_HEIGHT * 4);
    }

    #[test]
    fn rejects_compressed_and_unsupported_bmp() {
        let mut bytes = bmp(1, 1, 24, &[[1, 2, 3]]);
        bytes[30..34].copy_from_slice(&1u32.to_le_bytes());
        assert!(decode_bmp(&bytes).is_err());
        let mut bytes = bmp(1, 1, 24, &[[1, 2, 3]]);
        bytes[28..30].copy_from_slice(&16u16.to_le_bytes());
        assert!(decode_bmp(&bytes).is_err());
    }
}
