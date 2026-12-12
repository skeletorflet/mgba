//! PNG differential tests: every encode/decode path is cross-checked against libpng.

mod common;

use std::fs;

use common::*;
use util_image::{ColorFormat, Image, PngError, decode_png, encode_png_to_vec, is_png};

const PNG_FORMATS: [ColorFormat; 20] = [
    ColorFormat::Xbgr8,
    ColorFormat::Xrgb8,
    ColorFormat::Bgrx8,
    ColorFormat::Rgbx8,
    ColorFormat::Abgr8,
    ColorFormat::Argb8,
    ColorFormat::Bgra8,
    ColorFormat::Rgba8,
    ColorFormat::Rgb5,
    ColorFormat::Bgr5,
    ColorFormat::Rgb565,
    ColorFormat::Bgr565,
    ColorFormat::Argb5,
    ColorFormat::Abgr5,
    ColorFormat::Rgba5,
    ColorFormat::Bgra5,
    ColorFormat::Rgb8,
    ColorFormat::Bgr8,
    ColorFormat::L8,
    ColorFormat::Pal8,
];

struct Pair {
    c: *mut CImage,
    rust: Image,
}

impl Pair {
    fn new(format: ColorFormat, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let (width, height, stride) = (7, 5, 9);
        let data = rng.bytes((stride * height) as usize * format.bytes());
        let c = unsafe {
            oracle_image_from_buffer(width, height, stride, format_raw(format), data.as_ptr())
        };
        assert!(!c.is_null(), "C image {format:?} seed {seed}");
        let rust = Image::from_const_buffer(width, height, stride, format, &data)
            .unwrap_or_else(|| panic!("Rust image {format:?} seed {seed}"));
        let mut pair = Self { c, rust };
        if format == ColorFormat::Pal8 {
            let entries = 6;
            pair.rust.set_palette_size(entries);
            unsafe { oracle_set_palette_size(pair.c, entries) };
            for (index, color) in rng.u32s(entries as usize).into_iter().enumerate() {
                pair.rust.set_palette_entry(index as u32, color);
                unsafe { oracle_set_palette_entry(pair.c, index as u32, color) };
            }
            // libpng rejects palette indices outside the PLTE chunk.
            for y in 0..height {
                for x in 0..width {
                    let index = u32::from(data[(y * stride + x) as usize]) % entries;
                    pair.rust.set_pixel_raw(x, y, index);
                    unsafe { oracle_set_pixel_raw(pair.c, x, y, index) };
                }
            }
        }
        pair
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        unsafe { oracle_image_destroy(self.c) };
    }
}

fn save_c(image: *const CImage) -> Vec<u8> {
    let mut data = std::ptr::null_mut();
    let mut size = 0usize;
    let ok = unsafe { oracle_save_png(image, &mut data, &mut size) };
    assert_eq!(ok, 1, "C PNG save failed");
    assert!(!data.is_null());
    let bytes = unsafe { std::slice::from_raw_parts(data, size).to_vec() };
    unsafe { oracle_free(data.cast()) };
    bytes
}

fn load_c(bytes: &[u8]) -> *mut CImage {
    unsafe { oracle_load_png(bytes.as_ptr(), bytes.len()) }
}

fn assert_decoders_agree(bytes: &[u8], context: &str) {
    let rust = decode_png(bytes).unwrap_or_else(|error| panic!("{context}: Rust decode: {error}"));
    let c = load_c(bytes);
    assert!(!c.is_null(), "{context}: C decode failed");
    assert_eq!(
        unsafe { snapshot_c(c) },
        snapshot_rust(&rust),
        "{context}: decoders disagree"
    );
    unsafe { oracle_image_destroy(c) };
}

#[test]
fn rust_encoder_produces_images_both_decoders_agree_on() {
    for (index, format) in PNG_FORMATS.into_iter().enumerate() {
        let pair = Pair::new(format, 0x9000 + index as u64);
        let bytes = encode_png_to_vec(&pair.rust).expect("Rust PNG encode");
        assert!(is_png(&bytes), "{format:?}: Rust signature");
        assert_eq!(
            unsafe { oracle_is_png(bytes.as_ptr(), bytes.len()) },
            1,
            "{format:?}: C signature"
        );
        assert_decoders_agree(&bytes, &format!("Rust-encoded {format:?}"));
    }
}

#[test]
fn c_encoder_produces_images_both_decoders_agree_on() {
    for (index, format) in PNG_FORMATS.into_iter().enumerate() {
        let pair = Pair::new(format, 0xA000 + index as u64);
        let bytes = save_c(pair.c);
        assert!(is_png(&bytes), "{format:?}: C output has PNG signature");
        assert_decoders_agree(&bytes, &format!("C-encoded {format:?}"));
    }
}

#[test]
fn rust_round_trip_keeps_pixels() {
    for (index, format) in PNG_FORMATS.into_iter().enumerate() {
        let pair = Pair::new(format, 0xB000 + index as u64);
        let decoded =
            decode_png(encode_png_to_vec(&pair.rust).expect("encode").as_slice()).expect("decode");
        let label = format!("{format:?}");
        if format == ColorFormat::Pal8 {
            assert_eq!(decoded.format(), ColorFormat::Pal8, "{label}");
            assert_eq!(
                decoded.pal_size(),
                pair.rust.pal_size(),
                "{label}: pal size"
            );
            assert_eq!(
                decoded.palette_entries(),
                pair.rust.palette_entries(),
                "{label}: palette"
            );
            for y in 0..decoded.height() {
                for x in 0..decoded.width() {
                    assert_eq!(
                        decoded.get_pixel_raw(x, y),
                        pair.rust.get_pixel_raw(x, y),
                        "{label}: index {x},{y}"
                    );
                }
            }
            continue;
        }
        // 8-bit formats round-trip their ARGB8 value exactly. 5/6-bit formats are expanded by the
        // PNG row converters (bit replication), so their cross-decoder check above is the contract.
        if matches!(
            format,
            ColorFormat::Xbgr8
                | ColorFormat::Xrgb8
                | ColorFormat::Bgrx8
                | ColorFormat::Rgbx8
                | ColorFormat::Abgr8
                | ColorFormat::Argb8
                | ColorFormat::Bgra8
                | ColorFormat::Rgba8
                | ColorFormat::Rgb8
                | ColorFormat::Bgr8
                | ColorFormat::L8
        ) {
            for y in 0..decoded.height() {
                for x in 0..decoded.width() {
                    assert_eq!(
                        decoded.get_pixel(x, y),
                        pair.rust.get_pixel(x, y),
                        "{label}: pixel {x},{y}"
                    );
                }
            }
        }
    }
}

#[test]
fn color_types_and_palette_are_preserved() {
    for (index, format) in PNG_FORMATS.into_iter().enumerate() {
        let pair = Pair::new(format, 0xC000 + index as u64);
        let bytes = encode_png_to_vec(&pair.rust).expect("encode");
        let decoder = png::Decoder::new(bytes.as_slice());
        let reader = decoder.read_info().expect("PNG header");
        let info = reader.info();
        assert_eq!(info.bit_depth, png::BitDepth::Eight, "{format:?}: depth");
        let expected = match format {
            ColorFormat::L8 => png::ColorType::Grayscale,
            ColorFormat::Pal8 => png::ColorType::Indexed,
            format if format.has_alpha() => png::ColorType::Rgba,
            _ => png::ColorType::Rgb,
        };
        assert_eq!(info.color_type, expected, "{format:?}: color type");
        if format == ColorFormat::Pal8 {
            let palette = info.palette.as_deref().expect("indexed palette");
            assert_eq!(palette.len(), pair.rust.pal_size() as usize * 3);
            let trns = info.trns.as_deref().expect("tRNS chunk");
            assert_eq!(trns.len(), pair.rust.pal_size() as usize);
            for (index, entry) in pair.rust.palette_entries().iter().enumerate() {
                assert_eq!(palette[index * 3], (entry >> 16) as u8);
                assert_eq!(palette[index * 3 + 1], (entry >> 8) as u8);
                assert_eq!(palette[index * 3 + 2], *entry as u8);
                assert_eq!(trns[index], (entry >> 24) as u8);
            }
        } else {
            assert!(info.palette.is_none(), "{format:?}: no palette");
            assert!(info.trns.is_none(), "{format:?}: no tRNS");
        }
    }
}

#[test]
fn loader_format_mapping_matches_c() {
    let expected = [
        (ColorFormat::Rgba8, ColorFormat::Abgr8),
        (ColorFormat::Xbgr8, ColorFormat::Xbgr8),
        (ColorFormat::Rgb8, ColorFormat::Xbgr8),
        (ColorFormat::Rgb565, ColorFormat::Xbgr8),
        (ColorFormat::L8, ColorFormat::L8),
        (ColorFormat::Pal8, ColorFormat::Pal8),
    ];
    for (index, (source, loaded)) in expected.into_iter().enumerate() {
        let pair = Pair::new(source, 0xD000 + index as u64);
        let decoded = decode_png(save_c(pair.c).as_slice()).expect("decode C PNG");
        assert_eq!(decoded.format(), loaded, "{source:?} loads as {loaded:?}");
        assert_eq!(decoded.stride(), decoded.width());
        assert_eq!(decoded.depth(), loaded.bytes());
    }
}

#[test]
fn file_round_trips_through_c_and_rust() {
    let directory = std::env::temp_dir();
    let base = format!("mgba-util-image-{}", std::process::id());
    let c_path = directory.join(format!("{base}-c.png"));
    let rust_path = directory.join(format!("{base}-rust.png"));
    let not_png = directory.join(format!("{base}-not.png"));

    let pair = Pair::new(ColorFormat::Rgba8, 0xE000);
    let c_path_string = c_string(c_path.to_str().expect("utf-8 path"));
    let format = c_string("png");
    assert_eq!(
        unsafe { oracle_save_file(pair.c, c_path_string.as_ptr(), format.as_ptr()) },
        1
    );
    let loaded = Image::load(&c_path).expect("Rust loads C file");
    let c_file_bytes = fs::read(&c_path).expect("read C file");
    let c_decoded = load_c(&c_file_bytes);
    assert!(!c_decoded.is_null());
    assert_eq!(
        unsafe { snapshot_c(c_decoded) },
        snapshot_rust(&loaded),
        "C file -> Rust loader"
    );
    unsafe { oracle_image_destroy(c_decoded) };

    assert!(pair.rust.save(&rust_path, "png"), "Rust save");
    let c_loaded = unsafe { oracle_load_file(c_path_string.as_ptr()) };
    assert!(!c_loaded.is_null());
    unsafe { oracle_image_destroy(c_loaded) };
    let rust_path_string = c_string(rust_path.to_str().expect("utf-8 path"));
    let c_loaded = unsafe { oracle_load_file(rust_path_string.as_ptr()) };
    assert!(!c_loaded.is_null(), "C loads Rust file");
    let rust_bytes = fs::read(&rust_path).expect("read Rust PNG");
    let rust_decoded = decode_png(rust_bytes.as_slice()).expect("decode Rust file");
    assert_eq!(
        unsafe { snapshot_c(c_loaded) },
        snapshot_rust(&rust_decoded),
        "Rust file -> C loader"
    );
    unsafe { oracle_image_destroy(c_loaded) };

    fs::write(&not_png, b"not a png").expect("write non-PNG");
    assert!(Image::load(&not_png).is_none());
    let not_png_string = c_string(not_png.to_str().expect("utf-8 path"));
    assert!(unsafe { oracle_load_file(not_png_string.as_ptr()) }.is_null());

    let _ = fs::remove_file(&c_path);
    let _ = fs::remove_file(&rust_path);
    let _ = fs::remove_file(&not_png);
}

#[test]
fn signature_and_error_paths() {
    assert!(!is_png(b""));
    assert!(!is_png(b"\x89PNG"));
    assert!(!is_png(b"GIF89a\x01\x00\x00\x00"));
    let gif = [0x47u8, 0x49, 0x46, 0x38, 0x39, 0x61, 1, 0, 0, 0];
    assert_eq!(unsafe { oracle_is_png(gif.as_ptr(), gif.len()) }, 0);
    assert!(decode_png(b"definitely not a png".as_slice()).is_err());
    assert!(Image::from_png_bytes(b"definitely not a png").is_none());

    let mut unpaletted = Image::new(2, 2, ColorFormat::Pal8).expect("paletted image");
    unpaletted.set_palette_size(0);
    assert!(matches!(
        encode_png_to_vec(&unpaletted),
        Err(PngError::InvalidPalette)
    ));
    let c_empty_palette = unsafe { oracle_image_create(2, 2, 2, format_raw(ColorFormat::Pal8)) };
    assert!(!c_empty_palette.is_null());
    unsafe { oracle_set_palette_size(c_empty_palette, 0) };
    let mut data = std::ptr::null_mut();
    let mut size = 0usize;
    assert_eq!(
        unsafe { oracle_save_png(c_empty_palette, &mut data, &mut size) },
        0,
        "C refuses an empty palette"
    );
    unsafe { oracle_image_destroy(c_empty_palette) };

    let any = Image::new(2, 2, ColorFormat::Any).expect("zero-depth image like C");
    assert!(matches!(
        encode_png_to_vec(&any),
        Err(PngError::UnsupportedColorFormat(ColorFormat::Any))
    ));

    // Grayscale+alpha is a 2-channel PNG, which the C loader rejects (only 1/3/4 channels).
    let mut gray_alpha = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut gray_alpha, 2, 2);
        encoder.set_color(png::ColorType::GrayscaleAlpha);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("gray alpha header");
        writer
            .write_image_data(&[0, 255, 64, 128, 255, 0, 32, 192])
            .expect("data");
    }
    assert!(decode_png(gray_alpha.as_slice()).is_err());
    let c_gray_alpha = load_c(&gray_alpha);
    assert!(c_gray_alpha.is_null(), "C rejects grayscale+alpha");
}

#[test]
fn sub_8_bit_images_expand_to_one_byte_per_pixel() {
    // The C loader read packed rows into a stride == width buffer; this port expands them.
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 5, 2);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Four);
        let mut writer = encoder.write_header().expect("gray4 header");
        writer
            .write_image_data(&[0x12, 0x30, 0x45, 0x67, 0x89, 0xA0])
            .expect("gray4 data");
    }
    let image = decode_png(bytes.as_slice()).expect("decode gray4");
    assert_eq!(image.format(), ColorFormat::L8);
    let expected = [0x11, 0x22, 0x33, 0x00, 0x44, 0x66, 0x77, 0x88, 0x99, 0xAA];
    assert_eq!(&image.data()[..10], &expected);
}

#[test]
fn sub_8_bit_palette_and_16_bit_samples_decode() {
    // 4-bit indexed: the C loader would write packed rows into a one-byte-per-pixel buffer;
    // this port expands the indices (not the 0..255 grayscale scale).
    let mut palette = Vec::with_capacity(16 * 3);
    let mut trns = Vec::with_capacity(16);
    for index in 0..16u8 {
        palette.extend_from_slice(&[index * 16, 255 - index * 16, index]);
        trns.push(index * 10);
    }
    let mut indexed = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut indexed, 3, 1);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Four);
        encoder.set_palette(palette.clone());
        encoder.set_trns(trns.clone());
        let mut writer = encoder.write_header().expect("indexed header");
        writer
            .write_image_data(&[0x12, 0x30])
            .expect("indexed data");
    }
    let image = decode_png(indexed.as_slice()).expect("decode indexed4");
    assert_eq!(image.format(), ColorFormat::Pal8);
    assert_eq!(image.pal_size(), 16);
    assert_eq!(image.stride(), 3);
    assert_eq!(&image.data()[..3], &[1, 2, 3]);
    for index in 0..16 {
        let entry = image.palette_entries()[index];
        assert_eq!((entry >> 16) as u8, palette[index * 3]);
        assert_eq!((entry >> 8) as u8, palette[index * 3 + 1]);
        assert_eq!(entry as u8, palette[index * 3 + 2]);
        assert_eq!((entry >> 24) as u8, trns[index]);
    }

    // 1-bit grayscale.
    let mut gray = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut gray, 8, 1);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::One);
        let mut writer = encoder.write_header().expect("gray1 header");
        writer.write_image_data(&[0b1010_1010]).expect("gray1 data");
    }
    let image = decode_png(gray.as_slice()).expect("decode gray1");
    assert_eq!(image.data(), &[255, 0, 255, 0, 255, 0, 255, 0]);

    // 16-bit RGB is scaled to 8 bits the way libpng's `png_set_scale_16` does.
    let mut rgb16 = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut rgb16, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().expect("rgb16 header");
        writer
            .write_image_data(&[
                0xFF, 0xFF, 0x00, 0x00, 0x80, 0x80, 0xFF, 0x00, 0x01, 0x00, 0xFE, 0xFF,
            ])
            .expect("rgb16 data");
    }
    let image = decode_png(rgb16.as_slice()).expect("decode rgb16");
    assert_eq!(image.format(), ColorFormat::Xbgr8);
    assert_eq!(&image.data()[..8], &[255, 0, 128, 255, 254, 1, 254, 255]);
}
