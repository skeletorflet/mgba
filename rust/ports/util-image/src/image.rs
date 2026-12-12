//! The owned image type and operations from `src/util/image.c`.

use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::format::{ColorFormat, convert_color, mix_argb8};
use crate::geometry::Rectangle;
use crate::geometry::intersection;
use crate::png_io::{self, PngError};

/// An owned image, matching `struct mImage`.
///
/// `data` is `stride * height` pixels of `depth` bytes, little-endian. Indices 0..`pal_size` of
/// `palette` are meaningful for [`ColorFormat::Pal8`].
#[derive(Clone)]
pub struct Image {
    data: Vec<u8>,
    palette: Option<Box<[u32; 256]>>,
    width: u32,
    height: u32,
    stride: u32,
    depth: usize,
    pal_size: u32,
    format: ColorFormat,
}

impl Image {
    /// Creates a tightly-packed image, mirroring `mImageCreate`.
    pub fn new(width: u32, height: u32, format: ColorFormat) -> Option<Self> {
        Self::with_stride(width, height, width, format)
    }

    /// Creates an image with an explicit row stride, mirroring `mImageCreateWithStride`.
    ///
    /// Returns `None` for a zero dimension or for the same size limit the C version enforces.
    pub fn with_stride(width: u32, height: u32, stride: u32, format: ColorFormat) -> Option<Self> {
        if width < 1 || height < 1 {
            return None;
        }
        if u64::from(stride) * u64::from(height) * 4 >= u64::from(u32::MAX) {
            return None;
        }
        let depth = format.bytes();
        let len = data_len(stride, height, depth)?;
        let data = zeroed(len)?;
        let (palette, pal_size) = if format == ColorFormat::Pal8 {
            (Some(Box::new([0; 256])), 1)
        } else {
            (None, 0)
        };
        Some(Self {
            data,
            palette,
            width,
            height,
            stride,
            depth,
            pal_size,
            format,
        })
    }

    /// Copies a pixel buffer into a new image, mirroring `mImageCreateFromConstBuffer`.
    ///
    /// Returns `None` when `pixels` is shorter than `stride * height * depth`.
    pub fn from_const_buffer(
        width: u32,
        height: u32,
        stride: u32,
        format: ColorFormat,
        pixels: &[u8],
    ) -> Option<Self> {
        let mut image = Self::with_stride(width, height, stride, format)?;
        let len = image.data.len();
        if pixels.len() < len {
            return None;
        }
        image.data.copy_from_slice(&pixels[..len]);
        Some(image)
    }

    pub(crate) fn from_parts(
        width: u32,
        height: u32,
        stride: u32,
        format: ColorFormat,
        data: Vec<u8>,
        palette: Option<Box<[u32; 256]>>,
        pal_size: u32,
    ) -> Option<Self> {
        let depth = format.bytes();
        if data.len() != data_len(stride, height, depth)? {
            return None;
        }
        Some(Self {
            data,
            palette,
            width,
            height,
            stride,
            depth,
            pal_size: pal_size.min(256),
            format,
        })
    }

    /// Loads a PNG file, mirroring `mImageLoad`. Non-PNG data yields `None`.
    pub fn load<P: AsRef<Path>>(path: P) -> Option<Self> {
        let bytes = fs::read(path).ok()?;
        Self::from_png_bytes(&bytes)
    }

    /// Loads PNG bytes if they carry the PNG signature, mirroring `mImageLoadVF`.
    pub fn from_png_bytes(bytes: &[u8]) -> Option<Self> {
        if !png_io::is_png(bytes) {
            return None;
        }
        png_io::decode_png(bytes).ok()
    }

    /// Saves the image, mirroring `mImageSave`.
    ///
    /// As in C, the path is opened (and truncated) before the format is validated, so an
    /// unsupported `format` leaves an empty file. Only `png` (case-insensitive) is supported.
    pub fn save<P: AsRef<Path>>(&self, path: P, format: &str) -> bool {
        let Ok(file) = fs::File::create(path) else {
            return false;
        };
        if !format.eq_ignore_ascii_case("png") {
            return false;
        }
        png_io::encode_png(self, BufWriter::new(file)).is_ok()
    }

    /// Writes the image to `writer`, mirroring `mImageSaveVF`.
    pub fn save_to<W: Write>(&self, writer: W, format: &str) -> Result<(), PngError> {
        if !format.eq_ignore_ascii_case("png") {
            return Err(PngError::UnsupportedFileFormat);
        }
        png_io::encode_png(self, writer)
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn stride(&self) -> u32 {
        self.stride
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    pub fn format(&self) -> ColorFormat {
        self.format
    }

    pub fn pal_size(&self) -> u32 {
        self.pal_size
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// The full 256-entry palette of a paletted image.
    pub fn palette(&self) -> Option<&[u32; 256]> {
        self.palette.as_deref()
    }

    /// The first `pal_size` palette entries.
    pub fn palette_entries(&self) -> &[u32] {
        match &self.palette {
            Some(palette) => &palette[..self.pal_size as usize],
            None => &[],
        }
    }

    fn pixel_offset(&self, x: u32, y: u32) -> usize {
        ((u64::from(self.stride) * u64::from(y) + u64::from(x)) * self.depth as u64) as usize
    }

    /// Reads a pixel without conversion, mirroring `mImageGetPixelRaw`. Out-of-bounds is 0.
    pub fn get_pixel_raw(&self, x: u32, y: u32) -> u32 {
        if x >= self.width || y >= self.height {
            return 0;
        }
        let offset = self.pixel_offset(x, y);
        match self.depth {
            1 => u32::from(self.data[offset]),
            2 => u32::from(u16::from_le_bytes([
                self.data[offset],
                self.data[offset + 1],
            ])),
            3 => {
                u32::from(self.data[offset])
                    | u32::from(self.data[offset + 1]) << 8
                    | u32::from(self.data[offset + 2]) << 16
            }
            4 => u32::from_le_bytes([
                self.data[offset],
                self.data[offset + 1],
                self.data[offset + 2],
                self.data[offset + 3],
            ]),
            _ => 0,
        }
    }

    /// Reads a pixel converted to ARGB8, mirroring `mImageGetPixel`.
    pub fn get_pixel(&self, x: u32, y: u32) -> u32 {
        self.image_color_convert(self.get_pixel_raw(x, y), ColorFormat::Argb8)
    }

    /// Writes a raw pixel, mirroring `mImageSetPixelRaw`. Out-of-bounds writes are dropped.
    pub fn set_pixel_raw(&mut self, x: u32, y: u32, color: u32) {
        if x >= self.width || y >= self.height {
            return;
        }
        let offset = self.pixel_offset(x, y);
        match self.depth {
            1 => self.data[offset] = color as u8,
            2 => self.data[offset..offset + 2].copy_from_slice(&(color as u16).to_le_bytes()),
            3 => {
                self.data[offset] = color as u8;
                self.data[offset + 1] = (color >> 8) as u8;
                self.data[offset + 2] = (color >> 16) as u8;
            }
            4 => self.data[offset..offset + 4].copy_from_slice(&color.to_le_bytes()),
            _ => {}
        }
    }

    /// Writes an ARGB8 pixel converted to the image format, mirroring `mImageSetPixel`.
    pub fn set_pixel(&mut self, x: u32, y: u32, color: u32) {
        let color = convert_color(color, ColorFormat::Argb8, self.format);
        self.set_pixel_raw(x, y, color);
    }

    /// Converts a raw pixel of this image to another format, honoring the palette.
    pub fn image_color_convert(&self, color: u32, to: ColorFormat) -> u32 {
        if self.format != ColorFormat::Pal8 {
            return convert_color(color, self.format, to);
        }
        let color = if color < self.pal_size {
            self.palette
                .as_ref()
                .map_or(0, |palette| palette[color as usize])
        } else {
            color
        };
        convert_color(color, ColorFormat::Argb8, to)
    }

    /// Clamps/sets the number of palette entries, mirroring `mImageSetPaletteSize`.
    pub fn set_palette_size(&mut self, count: u32) {
        if self.format != ColorFormat::Pal8 {
            return;
        }
        self.pal_size = count.min(256);
    }

    /// Sets one palette entry (ARGB8), mirroring `mImageSetPaletteEntry`.
    pub fn set_palette_entry(&mut self, index: u32, color: u32) {
        if self.format != ColorFormat::Pal8 || index >= 256 {
            return;
        }
        if let Some(palette) = &mut self.palette {
            palette[index as usize] = color;
        }
    }

    /// Converts to another format, mirroring `mImageConvertToFormat`.
    ///
    /// Quantization to [`ColorFormat::Pal8`] is not handled here, matching the C function.
    pub fn convert_to_format(&self, format: ColorFormat) -> Option<Self> {
        if format == ColorFormat::Pal8 {
            return None;
        }
        if format == self.format {
            let mut copy = self.clone();
            copy.palette = None;
            copy.pal_size = 0;
            return Some(copy);
        }
        let depth = format.bytes();
        let len = data_len(self.width, self.height, depth)?;
        let data = zeroed(len)?;
        let mut converted = Self {
            data,
            palette: None,
            width: self.width,
            height: self.height,
            stride: self.width,
            depth,
            pal_size: 0,
            format,
        };
        for y in 0..self.height {
            for x in 0..self.width {
                let color = self.get_pixel_raw(x, y);
                let color = self.image_color_convert(color, format);
                converted.set_pixel_raw(x, y, color);
            }
        }
        Some(converted)
    }

    /// Copies `source` at `(x, y)`, converting pixels, mirroring `mImageBlit`.
    ///
    /// Blitting into a paletted image is a no-op, as in C.
    pub fn blit(&mut self, source: &Self, x: i32, y: i32) {
        if self.format == ColorFormat::Pal8 {
            return;
        }
        let Some(bounds) = composite_bounds(source, self, x, y) else {
            return;
        };
        for row in 0..bounds.src_rect.height as u32 {
            for column in 0..bounds.src_rect.width as u32 {
                let color = source.get_pixel_raw(
                    (bounds.src_start_x + column as i32) as u32,
                    (bounds.src_start_y + row as i32) as u32,
                );
                let color = source.image_color_convert(color, self.format);
                self.set_pixel_raw(
                    (bounds.dst_start_x + column as i32) as u32,
                    (bounds.dst_start_y + row as i32) as u32,
                    color,
                );
            }
        }
    }

    /// Alpha-blends `source` at `(x, y)`, mirroring `mImageComposite`.
    ///
    /// Sources without alpha (or paletted destinations) fall back to [`Image::blit`] semantics.
    pub fn composite(&mut self, source: &Self, x: i32, y: i32) {
        if !source.format.has_alpha() {
            self.blit(source, x, y);
            return;
        }
        if self.format == ColorFormat::Pal8 {
            return;
        }
        let Some(bounds) = composite_bounds(source, self, x, y) else {
            return;
        };
        for row in 0..bounds.src_rect.height as u32 {
            for column in 0..bounds.src_rect.width as u32 {
                let dest_x = (bounds.dst_start_x + column as i32) as u32;
                let dest_y = (bounds.dst_start_y + row as i32) as u32;
                let mut color = source.get_pixel_raw(
                    (bounds.src_start_x + column as i32) as u32,
                    (bounds.src_start_y + row as i32) as u32,
                );
                color = source.image_color_convert(color, ColorFormat::Argb8);
                if color < 0xFF00_0000 {
                    let color_b = convert_color(
                        self.get_pixel_raw(dest_x, dest_y),
                        self.format,
                        ColorFormat::Argb8,
                    );
                    color = mix_argb8(color, color_b);
                }
                let color = convert_color(color, ColorFormat::Argb8, self.format);
                self.set_pixel_raw(dest_x, dest_y, color);
            }
        }
    }

    /// Blends `source` with a fixed multiplier alpha, mirroring `mImageCompositeWithAlpha`.
    pub fn composite_with_alpha(&mut self, source: &Self, x: i32, y: i32, alpha: f32) {
        if (1.0..257.0 / 256.0).contains(&alpha) {
            self.composite(source, x, y);
            return;
        }
        if self.format == ColorFormat::Pal8 {
            return;
        }
        if alpha <= 0.0 {
            return;
        }
        let alpha = alpha.min(256.0);
        let Some(bounds) = composite_bounds(source, self, x, y) else {
            return;
        };
        let fixed_alpha = (alpha * 0x200 as f32) as u32;
        for row in 0..bounds.src_rect.height as u32 {
            for column in 0..bounds.src_rect.width as u32 {
                let dest_x = (bounds.dst_start_x + column as i32) as u32;
                let dest_y = (bounds.dst_start_y + row as i32) as u32;
                let mut color = source.get_pixel_raw(
                    (bounds.src_start_x + column as i32) as u32,
                    (bounds.src_start_y + row as i32) as u32,
                );
                color = source.image_color_convert(color, ColorFormat::Argb8);
                let mut pixel_alpha = (color >> 24) * fixed_alpha;
                pixel_alpha >>= 9;
                if pixel_alpha > 0xFF {
                    pixel_alpha = 0xFF;
                }
                color = (color & 0x00FF_FFFF) | (pixel_alpha << 24);
                let color_b = convert_color(
                    self.get_pixel_raw(dest_x, dest_y),
                    self.format,
                    ColorFormat::Argb8,
                );
                let color = mix_argb8(color, color_b);
                let color = convert_color(color, ColorFormat::Argb8, self.format);
                self.set_pixel_raw(dest_x, dest_y, color);
            }
        }
    }
}

pub(crate) struct CompositeBounds {
    pub(crate) src_rect: Rectangle,
    pub(crate) src_start_x: i32,
    pub(crate) src_start_y: i32,
    pub(crate) dst_start_x: i32,
    pub(crate) dst_start_y: i32,
}

pub(crate) fn composite_bounds(
    source: &Image,
    dest: &Image,
    x: i32,
    y: i32,
) -> Option<CompositeBounds> {
    let mut src_rect = Rectangle::new(x, y, source.width as i32, source.height as i32);
    let dst_rect = Rectangle::new(0, 0, dest.width as i32, dest.height as i32);
    if !intersection(&mut src_rect, &dst_rect) {
        return None;
    }
    let (src_start_x, dst_start_x) = if x < 0 {
        (x.saturating_neg(), 0)
    } else {
        (0, src_rect.x)
    };
    let (src_start_y, dst_start_y) = if y < 0 {
        (y.saturating_neg(), 0)
    } else {
        (0, src_rect.y)
    };
    Some(CompositeBounds {
        src_rect,
        src_start_x,
        src_start_y,
        dst_start_x,
        dst_start_y,
    })
}

fn data_len(stride: u32, height: u32, depth: usize) -> Option<usize> {
    usize::try_from(u64::from(stride) * u64::from(height) * depth as u64).ok()
}

fn zeroed(len: usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(len).ok()?;
    data.resize(len, 0);
    Some(data)
}
