//! Own tests for the safe image API: validation, stride preservation and error reporting.

use std::fs;

use util_image::{ColorFormat, Image, PngError};

#[test]
fn creation_validation() {
    assert!(Image::new(0, 1, ColorFormat::Xbgr8).is_none());
    assert!(Image::new(1, 0, ColorFormat::Xbgr8).is_none());
    assert!(Image::new(1, 1, ColorFormat::Xbgr8).is_some());
    assert!(Image::with_stride(1, 1, u32::MAX / 2, ColorFormat::Rgba8).is_none());
    assert!(Image::with_stride(1, 1, 4, ColorFormat::Rgba8).is_some());

    let mut image = Image::with_stride(3, 2, 5, ColorFormat::Rgba8).expect("image");
    assert_eq!(image.height(), 2);
    assert_eq!(image.stride(), 5);
    assert_eq!(image.depth(), 4);
    assert_eq!(image.data().len(), 5 * 2 * 4);
    assert!(image.palette().is_none());

    // Padding is preserved and untouched by pixel writes.
    image.set_pixel_raw(0, 0, 0xFFFF_FFFF);
    assert_eq!(image.get_pixel_raw(3, 0), 0);
    image.set_pixel_raw(3, 0, 0x1122_3344);
    assert_eq!(image.get_pixel_raw(3, 0), 0, "x == width is out of bounds");
    assert_eq!(&image.data()[4..8], &[0, 0, 0, 0]);
}

#[test]
fn paletted_images() {
    let mut image = Image::new(2, 2, ColorFormat::Pal8).expect("paletted");
    assert_eq!(image.pal_size(), 1);
    assert_eq!(image.depth(), 1);
    image.set_palette_size(1000);
    assert_eq!(image.pal_size(), 256);
    image.set_palette_entry(0, 0xAABB_CCDD);
    image.set_palette_entry(256, 0x1234_5678);
    assert_eq!(image.palette_entries()[0], 0xAABB_CCDD);
    assert_eq!(image.get_pixel(0, 0), 0xAABB_CCDD);
    image.set_palette_size(8);
    image.set_palette_entry(3, 0xFF00_FF00);
    image.set_pixel_raw(0, 0, 3);
    assert_eq!(image.get_pixel(0, 0), 0xFF00_FF00);
    // Indices outside `pal_size` are treated as an already-ARGB8 color, as in C.
    image.set_pixel_raw(0, 0, 200);
    assert_eq!(image.get_pixel(0, 0), 200);

    let mut direct = Image::new(2, 2, ColorFormat::Rgba8).expect("direct");
    direct.set_palette_size(4);
    direct.set_palette_entry(0, 0xFFFF_FFFF);
    assert_eq!(direct.pal_size(), 0);
    assert!(direct.palette().is_none());
}

#[test]
fn conversion_rules() {
    let image = Image::new(4, 3, ColorFormat::Rgba8).expect("image");
    assert!(image.convert_to_format(ColorFormat::Pal8).is_none());

    let same = image
        .convert_to_format(ColorFormat::Rgba8)
        .expect("same format");
    assert_eq!(same.stride(), image.stride());
    assert_eq!(same.data(), image.data());

    let converted = image
        .convert_to_format(ColorFormat::Rgb565)
        .expect("conversion");
    assert_eq!(converted.stride(), converted.width());
    assert_eq!(converted.depth(), 2);
    assert_eq!(converted.data().len(), 4 * 3 * 2);
}

#[test]
fn save_and_load_errors() {
    let image = Image::new(2, 2, ColorFormat::Rgba8).expect("image");
    let mut sink = Vec::new();
    assert!(matches!(
        image.save_to(&mut sink, "bmp"),
        Err(PngError::UnsupportedFileFormat)
    ));
    assert!(sink.is_empty());

    let directory =
        std::env::temp_dir().join(format!("mgba-util-image-api-{}", std::process::id()));
    fs::create_dir_all(&directory).expect("temp dir");
    let path = directory.join("image.bmp");
    assert!(!image.save(&path, "bmp"));
    // C opens/truncates the file before checking the format, so an empty file remains.
    assert!(path.exists());
    assert_eq!(fs::metadata(&path).expect("metadata").len(), 0);

    let png_path = directory.join("image.png");
    assert!(image.save(&png_path, "PNG"), "format is case-insensitive");
    assert!(Image::load(&png_path).is_some());
    assert!(Image::load(directory.join("missing.png")).is_none());
    let _ = fs::remove_dir_all(&directory);
}

#[test]
fn from_const_buffer_copies() {
    let mut source = vec![0xAAu8; 2 * 3 * 4];
    let image = Image::from_const_buffer(2, 3, 2, ColorFormat::Rgba8, &source).expect("image");
    source[0] = 0x55;
    assert_eq!(image.data()[0], 0xAA);
    assert!(Image::from_const_buffer(2, 3, 2, ColorFormat::Rgba8, &source[..23]).is_none());
}
