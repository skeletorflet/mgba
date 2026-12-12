//! PNG encoding and decoding, replacing `src/util/image/png-io.c` with the `png` crate.
//!
//! Color types and row conversions follow the C implementation: `X*`/`R*` formats are written as
//! 8-bit RGB, alpha formats as RGBA, `L8` as grayscale and `Pal8` as an 8-bit palette with a tRNS
//! chunk. Decoding produces the same in-memory formats as libpng did (`XBGR8`, `ABGR8`, `L8`,
//! `PAL8`); sub-8-bit grayscale and palette images are expanded to one byte per pixel, which the C
//! loader did not do correctly.
//!
//! PNG byte streams are not identical to libpng's: the Rust encoder uses its own deflate
//! implementation and adaptive filter heuristic. Decoded pixels are the compatibility contract,
//! and the differential tests check both directions against the C/libpng oracle.

use std::error::Error;
use std::fmt;
use std::io::{Read, Write};

use png::{AdaptiveFilterType, BitDepth, ColorType, Decoder, Encoder, Transformations};

use crate::format::ColorFormat;
use crate::image::Image;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// PNG failures.
#[derive(Debug)]
pub enum PngError {
    Io(std::io::Error),
    Encode(png::EncodingError),
    Decode(png::DecodingError),
    UnsupportedColorFormat(ColorFormat),
    UnsupportedFileFormat,
    InvalidPalette,
    TooLarge,
}

impl fmt::Display for PngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::Encode(error) => write!(f, "PNG encoding error: {error}"),
            Self::Decode(error) => write!(f, "PNG decoding error: {error}"),
            Self::UnsupportedColorFormat(format) => {
                write!(f, "unsupported color format: {format:?}")
            }
            Self::UnsupportedFileFormat => f.write_str("only the png format is supported"),
            Self::InvalidPalette => f.write_str("paletted image has no palette entries"),
            Self::TooLarge => f.write_str("image dimensions exceed the mGBA limit"),
        }
    }
}

impl Error for PngError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Encode(error) => Some(error),
            Self::Decode(error) => Some(error),
            Self::UnsupportedColorFormat(_)
            | Self::UnsupportedFileFormat
            | Self::InvalidPalette
            | Self::TooLarge => None,
        }
    }
}

impl From<std::io::Error> for PngError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<png::EncodingError> for PngError {
    fn from(error: png::EncodingError) -> Self {
        Self::Encode(error)
    }
}

impl From<png::DecodingError> for PngError {
    fn from(error: png::DecodingError) -> Self {
        Self::Decode(error)
    }
}

/// Whether `bytes` start with the PNG signature, mirroring `isPNG`.
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.len() >= PNG_SIGNATURE.len() && bytes[..PNG_SIGNATURE.len()] == PNG_SIGNATURE
}

/// Encodes `image` as PNG into `writer`, mirroring `mImageSavePNG`.
pub fn encode_png<W: Write>(image: &Image, writer: W) -> Result<(), PngError> {
    let color = header_color_type(image.format())?;
    let channels = output_channels(image.format());
    let mut encoder = Encoder::new(writer, image.width(), image.height());
    encoder.set_color(color);
    encoder.set_depth(BitDepth::Eight);
    encoder.set_adaptive_filter(AdaptiveFilterType::Adaptive);
    if image.format() == ColorFormat::Pal8 {
        let entries = image.pal_size().min(256) as usize;
        if entries == 0 {
            return Err(PngError::InvalidPalette);
        }
        let Some(palette) = image.palette() else {
            return Err(PngError::InvalidPalette);
        };
        let mut colors = Vec::with_capacity(entries * 3);
        let mut alpha = Vec::with_capacity(entries);
        for entry in &palette[..entries] {
            colors.push((entry >> 16) as u8);
            colors.push((entry >> 8) as u8);
            colors.push(*entry as u8);
            alpha.push((entry >> 24) as u8);
        }
        encoder.set_palette(colors);
        encoder.set_trns(alpha);
    }
    let mut png_writer = encoder.write_header()?;
    let mut stream = png_writer.stream_writer()?;

    let row_length = image.width() as usize * channels;
    let mut row = vec![0u8; row_length];
    let depth = image.depth();
    let stride_bytes = image.stride() as usize * depth;
    for y in 0..image.height() as usize {
        let source =
            &image.data()[y * stride_bytes..y * stride_bytes + image.width() as usize * depth];
        if image.format() == ColorFormat::L8 || image.format() == ColorFormat::Pal8 {
            row.copy_from_slice(source);
        } else {
            convert_row(image.format(), source, &mut row);
        }
        stream.write_all(&row)?;
    }
    stream.finish()?;
    png_writer.finish()?;
    Ok(())
}

/// Encodes `image` into a fresh PNG byte vector.
pub fn encode_png_to_vec(image: &Image) -> Result<Vec<u8>, PngError> {
    let mut bytes = Vec::new();
    encode_png(image, &mut bytes)?;
    Ok(bytes)
}

fn header_color_type(format: ColorFormat) -> Result<ColorType, PngError> {
    Ok(match format {
        ColorFormat::Xbgr8
        | ColorFormat::Xrgb8
        | ColorFormat::Bgrx8
        | ColorFormat::Rgbx8
        | ColorFormat::Rgb5
        | ColorFormat::Bgr5
        | ColorFormat::Rgb565
        | ColorFormat::Bgr565
        | ColorFormat::Rgb8
        | ColorFormat::Bgr8 => ColorType::Rgb,
        ColorFormat::Abgr8
        | ColorFormat::Argb8
        | ColorFormat::Bgra8
        | ColorFormat::Rgba8
        | ColorFormat::Argb5
        | ColorFormat::Abgr5
        | ColorFormat::Rgba5
        | ColorFormat::Bgra5 => ColorType::Rgba,
        ColorFormat::L8 => ColorType::Grayscale,
        ColorFormat::Pal8 => ColorType::Indexed,
        ColorFormat::Any => return Err(PngError::UnsupportedColorFormat(format)),
    })
}

fn output_channels(format: ColorFormat) -> usize {
    match format {
        ColorFormat::L8 | ColorFormat::Pal8 => 1,
        format if format.has_alpha() => 4,
        _ => 3,
    }
}

fn pixel_u16(row: &[u8], index: usize) -> u16 {
    u16::from_le_bytes([row[index * 2], row[index * 2 + 1]])
}

/// Converts one tightly-packed source row to the PNG row layout, mirroring `PNGWritePixels`.
fn convert_row(format: ColorFormat, source: &[u8], row: &mut [u8]) {
    match format {
        ColorFormat::Xbgr8 => {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                pixel.copy_from_slice(&source[x * 4..x * 4 + 3]);
            }
        }
        ColorFormat::Xrgb8 => {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                pixel[0] = source[x * 4 + 2];
                pixel[1] = source[x * 4 + 1];
                pixel[2] = source[x * 4];
            }
        }
        ColorFormat::Bgrx8 => {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                pixel[0] = source[x * 4 + 1];
                pixel[1] = source[x * 4 + 2];
                pixel[2] = source[x * 4 + 3];
            }
        }
        ColorFormat::Rgbx8 => {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                pixel[0] = source[x * 4 + 3];
                pixel[1] = source[x * 4 + 2];
                pixel[2] = source[x * 4 + 1];
            }
        }
        ColorFormat::Abgr8 => row.copy_from_slice(&source[..row.len()]),
        ColorFormat::Argb8 => {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                pixel[0] = source[x * 4 + 2];
                pixel[1] = source[x * 4 + 1];
                pixel[2] = source[x * 4];
                pixel[3] = source[x * 4 + 3];
            }
        }
        ColorFormat::Bgra8 => {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                pixel[0] = source[x * 4 + 1];
                pixel[1] = source[x * 4 + 2];
                pixel[2] = source[x * 4 + 3];
                pixel[3] = source[x * 4];
            }
        }
        ColorFormat::Rgba8 => {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                pixel[0] = source[x * 4 + 3];
                pixel[1] = source[x * 4 + 2];
                pixel[2] = source[x * 4 + 1];
                pixel[3] = source[x * 4];
            }
        }
        ColorFormat::Rgb5 => {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let c = pixel_u16(source, x);
                pixel[0] = ((c >> 7) & 0xF8) as u8;
                pixel[1] = ((c >> 2) & 0xF8) as u8;
                pixel[2] = ((c << 3) & 0xF8) as u8;
            }
        }
        ColorFormat::Bgr5 => {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let c = pixel_u16(source, x);
                pixel[0] = ((c << 3) & 0xF8) as u8;
                pixel[1] = ((c >> 2) & 0xF8) as u8;
                pixel[2] = ((c >> 7) & 0xF8) as u8;
            }
        }
        ColorFormat::Argb5 => {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let c = pixel_u16(source, x);
                pixel[0] = ((c >> 7) & 0xF8) as u8;
                pixel[1] = ((c >> 2) & 0xF8) as u8;
                pixel[2] = ((c << 3) & 0xF8) as u8;
                pixel[3] = ((c >> 15) * 0xFF) as u8;
            }
        }
        ColorFormat::Abgr5 => {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let c = pixel_u16(source, x);
                pixel[0] = ((c << 3) & 0xF8) as u8;
                pixel[1] = ((c >> 2) & 0xF8) as u8;
                pixel[2] = ((c >> 7) & 0xF8) as u8;
                pixel[3] = ((c >> 15) * 0xFF) as u8;
            }
        }
        ColorFormat::Rgba5 => {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let c = pixel_u16(source, x);
                pixel[0] = ((c >> 8) & 0xF8) as u8;
                pixel[1] = ((c >> 3) & 0xF8) as u8;
                pixel[2] = ((c << 2) & 0xF8) as u8;
                pixel[3] = ((c & 1) * 0xFF) as u8;
            }
        }
        ColorFormat::Bgra5 => {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let c = pixel_u16(source, x);
                pixel[0] = ((c << 2) & 0xF8) as u8;
                pixel[1] = ((c >> 3) & 0xF8) as u8;
                pixel[2] = ((c >> 8) & 0xF8) as u8;
                pixel[3] = ((c & 1) * 0xFF) as u8;
            }
        }
        ColorFormat::Rgb565 => {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let c = pixel_u16(source, x);
                pixel[0] = ((c >> 8) & 0xF8) as u8;
                pixel[1] = ((c >> 3) & 0xFC) as u8;
                pixel[2] = ((c << 3) & 0xF8) as u8;
            }
        }
        ColorFormat::Bgr565 => {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let c = pixel_u16(source, x);
                pixel[0] = ((c << 3) & 0xF8) as u8;
                pixel[1] = ((c >> 3) & 0xFC) as u8;
                pixel[2] = ((c >> 8) & 0xF8) as u8;
            }
        }
        ColorFormat::Rgb8 => {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                pixel[0] = source[x * 3 + 2];
                pixel[1] = source[x * 3 + 1];
                pixel[2] = source[x * 3];
            }
        }
        ColorFormat::Bgr8 => row.copy_from_slice(&source[..row.len()]),
        ColorFormat::L8 | ColorFormat::Pal8 | ColorFormat::Any => {
            row.copy_from_slice(&source[..row.len()]);
        }
    }
}

/// Decodes a PNG into the same in-memory formats the C loader produced.
pub fn decode_png<R: Read>(reader: R) -> Result<Image, PngError> {
    let mut decoder = Decoder::new(reader);
    decoder.set_transformations(Transformations::IDENTITY);
    let mut png_reader = decoder.read_info()?;

    let (width, height, color_type, bit_depth, palette, trns) = {
        let info = png_reader.info();
        (
            info.width,
            info.height,
            info.color_type,
            info.bit_depth,
            info.palette.as_ref().map(|palette| palette.to_vec()),
            info.trns.as_ref().map(|trns| trns.to_vec()),
        )
    };
    if u64::from(width) * u64::from(height) * 4 >= u64::from(u32::MAX) {
        return Err(PngError::TooLarge);
    }

    let buffer_size = png_reader.output_buffer_size();
    let mut buffer = vec![0u8; buffer_size];
    let output = png_reader.next_frame(&mut buffer)?;
    let line_size = output.line_size;

    match color_type {
        ColorType::Rgb => {
            let source = &buffer[..output.buffer_size()];
            decode_rgb(source, line_size, width, height, bit_depth)
        }
        ColorType::Rgba => {
            let source = &buffer[..output.buffer_size()];
            decode_rgba(source, line_size, width, height, bit_depth)
        }
        ColorType::Grayscale => {
            let source = &buffer[..output.buffer_size()];
            decode_grayscale(source, line_size, width, height, bit_depth)
        }
        ColorType::Indexed => decode_indexed(
            &buffer[..output.buffer_size()],
            line_size,
            width,
            height,
            bit_depth,
            palette.as_deref(),
            trns.as_deref(),
        ),
        ColorType::GrayscaleAlpha => Err(PngError::UnsupportedColorFormat(ColorFormat::Any)),
    }
}

fn sample_u8(high: u8, low: u8) -> u8 {
    let value = u32::from(high) << 8 | u32::from(low);
    ((value * 255 + 32895) >> 16) as u8
}

fn decode_rgb(
    source: &[u8],
    line_size: usize,
    width: u32,
    height: u32,
    bit_depth: BitDepth,
) -> Result<Image, PngError> {
    let bytes = match bit_depth {
        BitDepth::Eight => 3,
        BitDepth::Sixteen => 6,
        _ => return Err(PngError::UnsupportedColorFormat(ColorFormat::Xbgr8)),
    };
    let mut data = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height as usize {
        let row = &source[y * line_size..y * line_size + width as usize * bytes];
        for x in 0..width as usize {
            let (r, g, b) = if bytes == 3 {
                (row[x * 3], row[x * 3 + 1], row[x * 3 + 2])
            } else {
                (
                    sample_u8(row[x * 6], row[x * 6 + 1]),
                    sample_u8(row[x * 6 + 2], row[x * 6 + 3]),
                    sample_u8(row[x * 6 + 4], row[x * 6 + 5]),
                )
            };
            let offset = (y * width as usize + x) * 4;
            data[offset] = r;
            data[offset + 1] = g;
            data[offset + 2] = b;
            data[offset + 3] = 0xFF;
        }
    }
    Image::from_parts(width, height, width, ColorFormat::Xbgr8, data, None, 0)
        .ok_or(PngError::TooLarge)
}

fn decode_rgba(
    source: &[u8],
    line_size: usize,
    width: u32,
    height: u32,
    bit_depth: BitDepth,
) -> Result<Image, PngError> {
    let bytes = match bit_depth {
        BitDepth::Eight => 4,
        BitDepth::Sixteen => 8,
        _ => return Err(PngError::UnsupportedColorFormat(ColorFormat::Abgr8)),
    };
    let mut data = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height as usize {
        let row = &source[y * line_size..y * line_size + width as usize * bytes];
        for x in 0..width as usize {
            let offset = (y * width as usize + x) * 4;
            if bytes == 4 {
                data[offset..offset + 4].copy_from_slice(&row[x * 4..x * 4 + 4]);
            } else {
                for channel in 0..4 {
                    data[offset + channel] =
                        sample_u8(row[x * 8 + channel * 2], row[x * 8 + channel * 2 + 1]);
                }
            }
        }
    }
    Image::from_parts(width, height, width, ColorFormat::Abgr8, data, None, 0)
        .ok_or(PngError::TooLarge)
}

fn decode_grayscale(
    source: &[u8],
    line_size: usize,
    width: u32,
    height: u32,
    bit_depth: BitDepth,
) -> Result<Image, PngError> {
    let mut data = vec![0u8; width as usize * height as usize];
    for y in 0..height as usize {
        let row = &source[y * line_size..(y + 1) * line_size];
        for x in 0..width as usize {
            data[y * width as usize + x] = match bit_depth {
                BitDepth::One => unpack_bits(row, x, 1) * 255,
                BitDepth::Two => unpack_bits(row, x, 2) * 85,
                BitDepth::Four => unpack_bits(row, x, 4) * 17,
                BitDepth::Eight => row[x],
                BitDepth::Sixteen => sample_u8(row[x * 2], row[x * 2 + 1]),
            };
        }
    }
    Image::from_parts(width, height, width, ColorFormat::L8, data, None, 0)
        .ok_or(PngError::TooLarge)
}

fn decode_indexed(
    source: &[u8],
    line_size: usize,
    width: u32,
    height: u32,
    bit_depth: BitDepth,
    palette: Option<&[u8]>,
    trns: Option<&[u8]>,
) -> Result<Image, PngError> {
    let Some(palette) = palette else {
        return Err(PngError::InvalidPalette);
    };
    let entries = (palette.len() / 3).min(256);
    if entries == 0 {
        return Err(PngError::InvalidPalette);
    }
    let mut colors = Box::new([0u32; 256]);
    for (index, entry) in colors.iter_mut().take(entries).enumerate() {
        let red = u32::from(palette[index * 3]) << 16;
        let green = u32::from(palette[index * 3 + 1]) << 8;
        let blue = u32::from(palette[index * 3 + 2]);
        let alpha = trns
            .and_then(|trns| trns.get(index))
            .map_or(0xFF, |alpha| u32::from(*alpha));
        *entry = alpha << 24 | red | green | blue;
    }

    let mut data = vec![0u8; width as usize * height as usize];
    for y in 0..height as usize {
        let row = &source[y * line_size..(y + 1) * line_size];
        for x in 0..width as usize {
            data[y * width as usize + x] = match bit_depth {
                BitDepth::One => unpack_bits(row, x, 1),
                BitDepth::Two => unpack_bits(row, x, 2),
                BitDepth::Four => unpack_bits(row, x, 4),
                BitDepth::Eight => row[x],
                BitDepth::Sixteen => {
                    return Err(PngError::UnsupportedColorFormat(ColorFormat::Pal8));
                }
            };
        }
    }
    Image::from_parts(
        width,
        height,
        width,
        ColorFormat::Pal8,
        data,
        Some(colors),
        entries as u32,
    )
    .ok_or(PngError::TooLarge)
}

fn unpack_bits(row: &[u8], x: usize, depth: u8) -> u8 {
    let bit = x * depth as usize;
    let byte = row[bit / 8];
    let shift = 8 - depth as u32 - (bit as u32 % 8);
    (byte >> shift) & ((1u16 << depth) - 1) as u8
}
