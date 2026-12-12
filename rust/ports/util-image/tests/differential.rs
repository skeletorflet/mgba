//! Differential tests for the image core, color conversions and painter against `image.c`.

mod common;

use common::*;
use util_image::{ColorFormat, Image, Painter, convert_color, mix_argb8};

const FORMATS: [ColorFormat; 21] = [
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
    ColorFormat::Any,
];

/// A C image and its Rust twin, destroyed on drop.
struct Pair {
    c: *mut CImage,
    rust: Image,
    label: String,
}

impl Pair {
    fn new(
        label: String,
        width: u32,
        height: u32,
        stride: u32,
        format: ColorFormat,
        data: &[u8],
    ) -> Self {
        let c = unsafe {
            oracle_image_from_buffer(width, height, stride, format_raw(format), data.as_ptr())
        };
        assert!(!c.is_null(), "C image creation failed: {label}");
        let rust = Image::from_const_buffer(width, height, stride, format, data)
            .unwrap_or_else(|| panic!("Rust image creation failed: {label}"));
        let mut pair = Self { c, rust, label };
        if format == ColorFormat::Pal8 {
            // A fresh C palette is `malloc`ed without initialization; pin the one entry the C
            // image considers valid so snapshots are deterministic.
            pair.set_palette_size(1);
            pair.set_palette_entry(0, 0);
        }
        pair
    }

    fn set_palette_size(&mut self, size: u32) {
        unsafe { oracle_set_palette_size(self.c, size) };
        self.rust.set_palette_size(size);
    }

    fn set_palette_entry(&mut self, index: u32, color: u32) {
        unsafe { oracle_set_palette_entry(self.c, index, color) };
        self.rust.set_palette_entry(index, color);
    }

    fn assert_same(&self, context: &str) {
        let c = unsafe { snapshot_c(self.c) };
        let rust = snapshot_rust(&self.rust);
        assert_eq!(c, rust, "{}: {context}", self.label);
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        unsafe { oracle_image_destroy(self.c) };
    }
}

fn random_case(seed: u64, width: u32, height: u32, stride: u32, format: ColorFormat) -> Pair {
    let mut rng = Rng::new(seed);
    let len = (stride * height) as usize * format.bytes();
    let data = rng.bytes(len);
    Pair::new(
        format!("{format:?} {width}x{height} stride {stride} seed {seed}"),
        width,
        height,
        stride,
        format,
        &data,
    )
}

#[test]
fn color_conversion_matches_c() {
    let mut rng = Rng::new(0xC010_0001);
    let mut colors = vec![
        0,
        1,
        0x7FFF_FFFF,
        0x8000_0000,
        0xFFFF_FFFF,
        0x1234_5678,
        0x00FF_00FF,
    ];
    colors.extend(rng.u32s(64));
    for from in FORMATS {
        for to in FORMATS {
            for &color in &colors {
                let rust = convert_color(color, from, to);
                let c = unsafe { oracle_color_convert(color, format_raw(from), format_raw(to)) };
                assert_eq!(rust, c, "convert {color:#010X} {from:?} -> {to:?}");
            }
        }
    }
}

#[test]
fn mix_argb8_matches_c() {
    let mut rng = Rng::new(0xC010_0002);
    for _ in 0..512 {
        let a = rng.next_u32();
        let b = rng.next_u32();
        assert_eq!(
            mix_argb8(a, b),
            unsafe { oracle_mix_argb8(a, b) },
            "mix {a:#010X} {b:#010X}"
        );
    }
    let cases = [
        (0x0000_0000, 0x1122_3344),
        (0x0000_00FF, 0xFFFF_FFFF),
        (0xFFFF_FFFF, 0x0000_0000),
        (0x80FF_0000, 0x4000_FF00),
    ];
    for (a, b) in cases {
        assert_eq!(mix_argb8(a, b), unsafe { oracle_mix_argb8(a, b) });
    }
}

#[test]
fn creation_and_metadata_match_c() {
    for format in FORMATS {
        for &(width, height, stride) in &[(1u32, 1u32, 1u32), (5, 4, 3), (7, 3, 9)] {
            let len = (stride * height) as usize * format.bytes();
            let data = vec![0u8; len];
            let pair = Pair::new(
                format!("creation {format:?} {width}x{height}/{stride}"),
                width,
                height,
                stride,
                format,
                &data,
            );
            pair.assert_same("creation");
        }
    }
    assert!(Image::new(0, 4, ColorFormat::Xbgr8).is_none());
    assert!(Image::new(4, 0, ColorFormat::Xbgr8).is_none());
    assert!(
        Image::with_stride(1, 1, u32::MAX / 2, ColorFormat::Rgba8).is_none(),
        "the C stride limit must be preserved"
    );
    assert!(Image::from_const_buffer(2, 2, 2, ColorFormat::Rgba8, &[0; 15]).is_none());
    assert!(Image::from_const_buffer(2, 2, 2, ColorFormat::Rgba8, &[0; 16]).is_some());
}

#[test]
fn pixel_access_matches_c() {
    let mut rng = Rng::new(0xC010_0003);
    for format in FORMATS {
        if format == ColorFormat::Any {
            // The C getter aborts on a zero-depth image.
            continue;
        }
        let mut pair = random_case(rng.next_u32() as u64, 5, 4, 7, format);
        for _ in 0..300 {
            let x = rng.range(7);
            let y = rng.range(6);
            assert_eq!(
                pair.rust.get_pixel_raw(x, y),
                unsafe { oracle_get_pixel_raw(pair.c, x, y) },
                "{format:?} get raw {x},{y}"
            );
            assert_eq!(
                pair.rust.get_pixel(x, y),
                unsafe { oracle_get_pixel(pair.c, x, y) },
                "{format:?} get {x},{y}"
            );
            let color = rng.next_u32();
            pair.rust.set_pixel_raw(x, y, color);
            unsafe { oracle_set_pixel_raw(pair.c, x, y, color) };
            pair.rust.set_pixel(x, y, color);
            unsafe { oracle_set_pixel(pair.c, x, y, color) };
        }
        pair.assert_same("pixel access");
        assert_eq!(pair.rust.get_pixel_raw(5, 0), unsafe {
            oracle_get_pixel_raw(pair.c, 5, 0)
        });
        assert_eq!(pair.rust.get_pixel_raw(0, 4), unsafe {
            oracle_get_pixel_raw(pair.c, 0, 4)
        });
    }
}

#[test]
fn palette_operations_match_c() {
    let mut rng = Rng::new(0xC010_0004);
    let data = rng.bytes(4 * 3);
    let mut pair = Pair::new("palette".into(), 4, 3, 4, ColorFormat::Pal8, &data);
    for (index, color) in rng.u32s(300).into_iter().enumerate() {
        pair.set_palette_entry(index as u32, color);
    }
    pair.set_palette_size(300);
    assert_eq!(pair.rust.pal_size(), 256);
    for count in [0, 1, 6, 255, 256, 300] {
        pair.set_palette_size(count);
        pair.assert_same("palette size");
    }
    pair.set_palette_size(8);
    let colors = rng.u32s(12);
    for &color in &colors {
        for to in FORMATS {
            assert_eq!(
                pair.rust.image_color_convert(color, to),
                unsafe { oracle_image_color_convert(color, pair.c, format_raw(to)) },
                "palette convert {color:#010X} to {to:?}"
            );
        }
    }
    // Palette setters are no-ops on non-paletted images.
    let mut direct = Pair::new("direct".into(), 3, 3, 3, ColorFormat::Rgba8, &[7; 36]);
    direct.set_palette_size(4);
    direct.set_palette_entry(0, 0xAABB_CCDD);
    direct.assert_same("non-paletted palette no-op");
}

#[test]
fn format_conversion_matches_c() {
    let mut rng = Rng::new(0xC010_0005);
    for source_format in FORMATS {
        if source_format == ColorFormat::Any {
            continue;
        }
        let seed = rng.next_u32() as u64;
        let mut source = random_case(seed, 4, 3, 6, source_format);
        if source_format == ColorFormat::Pal8 {
            source.set_palette_size(6);
            for (index, color) in rng.u32s(6).into_iter().enumerate() {
                source.set_palette_entry(index as u32, color);
            }
        }
        let rust_source = source.rust.clone();
        for target in FORMATS {
            if target == ColorFormat::Pal8 {
                assert!(rust_source.convert_to_format(target).is_none());
                continue;
            }
            let c = unsafe { oracle_image_convert(source.c, format_raw(target)) };
            assert!(!c.is_null(), "C convert {source_format:?} -> {target:?}");
            let rust = rust_source
                .convert_to_format(target)
                .unwrap_or_else(|| panic!("Rust convert {source_format:?} -> {target:?}"));
            let expected = unsafe { snapshot_c(c) };
            assert_eq!(
                expected,
                snapshot_rust(&rust),
                "convert {source_format:?} -> {target:?}"
            );
            unsafe { oracle_image_destroy(c) };
        }
    }
}

#[test]
fn blit_matches_c() {
    let mut rng = Rng::new(0xC010_0006);
    let destinations = [
        ColorFormat::Xbgr8,
        ColorFormat::Abgr8,
        ColorFormat::Rgba8,
        ColorFormat::Rgb565,
        ColorFormat::L8,
        ColorFormat::Pal8,
    ];
    let sources = [
        ColorFormat::Xbgr8,
        ColorFormat::Abgr8,
        ColorFormat::Rgba8,
        ColorFormat::Argb5,
        ColorFormat::L8,
        ColorFormat::Pal8,
        ColorFormat::Rgb8,
    ];
    for destination in destinations {
        for source in sources {
            for &(x, y) in &[(-4, -3), (0, 0), (3, 2), (7, 6)] {
                let seed = rng.next_u32() as u64;
                let mut dest = random_case(seed, 6, 5, 8, destination);
                let mut src = random_case(seed ^ 0x5555, 5, 4, 7, source);
                if source == ColorFormat::Pal8 {
                    src.set_palette_size(8);
                    for (index, color) in rng.u32s(8).into_iter().enumerate() {
                        src.set_palette_entry(index as u32, color);
                    }
                }
                dest.rust.blit(&src.rust, x, y);
                unsafe { oracle_blit(dest.c, src.c, x, y) };
                dest.assert_same(&format!("blit {source:?} -> {destination:?} at {x},{y}"));
            }
        }
    }
}

#[test]
fn composite_matches_c() {
    let mut rng = Rng::new(0xC010_0007);
    let destinations = [
        ColorFormat::Xbgr8,
        ColorFormat::Abgr8,
        ColorFormat::Rgba8,
        ColorFormat::Rgb565,
        ColorFormat::Pal8,
    ];
    let sources = [
        ColorFormat::Xbgr8,
        ColorFormat::Abgr8,
        ColorFormat::Rgba8,
        ColorFormat::Argb5,
        ColorFormat::Rgba5,
        ColorFormat::L8,
        ColorFormat::Pal8,
    ];
    for destination in destinations {
        for source in sources {
            for &(x, y) in &[(-3, -2), (0, 0), (4, 3)] {
                for alpha in [0.0f32, 0.25, 0.5, 1.0, 257.0 / 256.0, 1.5, 2.0, 300.0] {
                    let seed = rng.next_u32() as u64;
                    let mut dest = random_case(seed, 6, 5, 8, destination);
                    let mut src = random_case(seed ^ 0xAAAA, 5, 4, 7, source);
                    if source == ColorFormat::Pal8 {
                        src.set_palette_size(8);
                        for (index, color) in rng.u32s(8).into_iter().enumerate() {
                            src.set_palette_entry(index as u32, color);
                        }
                    }
                    dest.rust.composite_with_alpha(&src.rust, x, y, alpha);
                    unsafe { oracle_composite_alpha(dest.c, src.c, x, y, alpha) };
                    dest.assert_same(&format!(
                        "composite alpha {source:?} -> {destination:?} at {x},{y} alpha {alpha}"
                    ));

                    let seed = rng.next_u32() as u64;
                    let mut dest = random_case(seed, 6, 5, 8, destination);
                    let mut src = random_case(seed ^ 0xBBBB, 5, 4, 7, source);
                    if source == ColorFormat::Pal8 {
                        src.set_palette_size(8);
                        for (index, color) in rng.u32s(8).into_iter().enumerate() {
                            src.set_palette_entry(index as u32, color);
                        }
                    }
                    dest.rust.composite(&src.rust, x, y);
                    unsafe { oracle_composite(dest.c, src.c, x, y) };
                    dest.assert_same(&format!(
                        "composite {source:?} -> {destination:?} at {x},{y}"
                    ));
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum PaintOp {
    Rectangle {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    Line {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    },
    Circle {
        x: i32,
        y: i32,
        diameter: i32,
    },
    Mask {
        mask_format: ColorFormat,
        x: i32,
        y: i32,
        seed: u64,
    },
}

#[allow(clippy::too_many_arguments)]
fn painter_case(
    format: ColorFormat,
    seed: u64,
    blend: bool,
    fill: bool,
    stroke_width: u32,
    stroke_color: u32,
    fill_color: u32,
    op: PaintOp,
) {
    let mut rng = Rng::new(seed);
    let data = rng.bytes(10 * 7 * format.bytes());
    let mut backing = Pair::new(
        format!("painter {format:?} seed {seed}"),
        8,
        7,
        10,
        format,
        &data,
    );
    // The C painter reads/writes through the image only; keep the Rust side identical.
    let c_painter = unsafe { oracle_painter_create(backing.c) };
    assert!(!c_painter.is_null());
    unsafe {
        oracle_painter_set(
            c_painter,
            i32::from(blend),
            i32::from(fill),
            stroke_width,
            stroke_color,
            fill_color,
        )
    };
    let mut rust_painter = Painter::new(&mut backing.rust);
    rust_painter.blend = blend;
    rust_painter.fill = fill;
    rust_painter.stroke_width = stroke_width;
    rust_painter.stroke_color = stroke_color;
    rust_painter.fill_color = fill_color;

    let description = match op {
        PaintOp::Rectangle {
            x,
            y,
            width,
            height,
        } => {
            rust_painter.draw_rectangle(x, y, width, height);
            unsafe { oracle_painter_draw_rectangle(c_painter, x, y, width, height) };
            format!("rect {x},{y} {width}x{height} blend {blend} fill {fill} stroke {stroke_width}")
        }
        PaintOp::Line { x1, y1, x2, y2 } => {
            rust_painter.draw_line(x1, y1, x2, y2);
            unsafe { oracle_painter_draw_line(c_painter, x1, y1, x2, y2) };
            format!("line {x1},{y1} {x2},{y2} blend {blend} stroke {stroke_width}")
        }
        PaintOp::Circle { x, y, diameter } => {
            rust_painter.draw_circle(x, y, diameter);
            unsafe { oracle_painter_draw_circle(c_painter, x, y, diameter) };
            format!("circle {x},{y} d{diameter} blend {blend} fill {fill} stroke {stroke_width}")
        }
        PaintOp::Mask {
            mask_format,
            x,
            y,
            seed,
        } => {
            let mut mask_rng = Rng::new(seed);
            let mask_len = (6 * 3) as usize * mask_format.bytes();
            let mask_data = mask_rng.bytes(mask_len);
            let mut mask_rust =
                Image::from_const_buffer(4, 3, 6, mask_format, &mask_data).expect("mask image");
            let mask_c = unsafe {
                oracle_image_from_buffer(4, 3, 6, format_raw(mask_format), mask_data.as_ptr())
            };
            if mask_format == ColorFormat::Pal8 {
                mask_rust.set_palette_size(1);
                unsafe { oracle_set_palette_size(mask_c, 1) };
            }
            rust_painter.draw_mask(&mask_rust, x, y);
            unsafe { oracle_painter_draw_mask(c_painter, mask_c, x, y) };
            unsafe { oracle_image_destroy(mask_c) };
            format!("mask {mask_format:?} at {x},{y} blend {blend} fill {fill}")
        }
    };

    assert_eq!(
        rust_painter.fill_color,
        unsafe { oracle_painter_fill_color(c_painter) },
        "{description}: painter fill color"
    );
    assert_eq!(
        rust_painter.stroke_color,
        unsafe { oracle_painter_stroke_color(c_painter) },
        "{description}: painter stroke color"
    );
    backing.label = format!("{description} on {}", backing.label);
    unsafe { oracle_painter_destroy(c_painter) };
    backing.assert_same("painter");
}

#[test]
fn painter_rectangles_match_c() {
    let mut rng = Rng::new(0xC010_0008);
    let formats = [
        ColorFormat::Xbgr8,
        ColorFormat::Argb8,
        ColorFormat::Rgba8,
        ColorFormat::Rgb565,
        ColorFormat::L8,
        ColorFormat::Pal8,
    ];
    for format in formats {
        for &(x, y, width, height) in &[
            (-3, -2, 1, 1),
            (0, 0, 4, 3),
            (2, 1, 20, 20),
            (6, 5, 3, 2),
            (1, 1, 0, 5),
            (1, 1, 5, 0),
            (2, 2, -3, 4),
        ] {
            for fill in [false, true] {
                for stroke_width in [0u32, 1, 3] {
                    for blend in [false, true] {
                        painter_case(
                            format,
                            rng.next_u32() as u64,
                            blend,
                            fill,
                            stroke_width,
                            rng.next_u32(),
                            rng.next_u32(),
                            PaintOp::Rectangle {
                                x,
                                y,
                                width,
                                height,
                            },
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn painter_lines_match_c() {
    let mut rng = Rng::new(0xC010_0009);
    let formats = [
        ColorFormat::Xbgr8,
        ColorFormat::Abgr8,
        ColorFormat::Rgb565,
        ColorFormat::L8,
        ColorFormat::Pal8,
    ];
    for format in formats {
        for &(x1, y1, x2, y2) in &[
            (0, 0, 7, 6),
            (7, 6, 0, 0),
            (0, 6, 7, 0),
            (3, 0, 3, 7),
            (0, 3, 7, 3),
            (-2, -1, 9, 8),
            (7, 6, 7, 6),
        ] {
            for stroke_width in [0u32, 1, 2, 4] {
                for blend in [false, true] {
                    for fill in [false, true] {
                        painter_case(
                            format,
                            rng.next_u32() as u64,
                            blend,
                            fill,
                            stroke_width,
                            rng.next_u32(),
                            rng.next_u32(),
                            PaintOp::Line { x1, y1, x2, y2 },
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn painter_circles_match_c() {
    let mut rng = Rng::new(0xC010_000A);
    let formats = [
        ColorFormat::Xbgr8,
        ColorFormat::Argb8,
        ColorFormat::Rgb565,
        ColorFormat::L8,
        ColorFormat::Pal8,
    ];
    for format in formats {
        for diameter in 1..=12 {
            for stroke_width in [0u32, 1, 2, 3] {
                for fill in [false, true] {
                    for &(x, y) in &[(0, 0), (3, 2), (-4, -3)] {
                        painter_case(
                            format,
                            rng.next_u32() as u64,
                            false,
                            fill,
                            stroke_width,
                            rng.next_u32(),
                            rng.next_u32(),
                            PaintOp::Circle { x, y, diameter },
                        );
                    }
                }
            }
        }
    }
    // A couple of blended circles, including overlapping the border.
    for diameter in [1, 2, 5, 9] {
        for stroke_width in [0u32, 1, 2] {
            for fill in [false, true] {
                painter_case(
                    ColorFormat::Argb8,
                    rng.next_u32() as u64,
                    true,
                    fill,
                    stroke_width,
                    rng.next_u32(),
                    rng.next_u32(),
                    PaintOp::Circle {
                        x: 4,
                        y: 3,
                        diameter,
                    },
                );
            }
        }
    }
}

#[test]
fn painter_masks_match_c() {
    let mut rng = Rng::new(0xC010_000B);
    let formats = [
        ColorFormat::Xbgr8,
        ColorFormat::Argb8,
        ColorFormat::Rgb565,
        ColorFormat::L8,
    ];
    let masks = [
        ColorFormat::L8,
        ColorFormat::Xbgr8,
        ColorFormat::Argb8,
        ColorFormat::Rgb8,
        ColorFormat::Pal8,
    ];
    for format in formats {
        for mask_format in masks {
            for &(x, y) in &[(-2, -1), (0, 0), (4, 3), (8, 6)] {
                for blend in [false, true] {
                    for fill_color in [0xFFFF_FFFFu32, 0x80FF_0000, 0x0000_0000] {
                        painter_case(
                            format,
                            rng.next_u32() as u64,
                            blend,
                            true,
                            0,
                            rng.next_u32(),
                            fill_color,
                            PaintOp::Mask {
                                mask_format,
                                x,
                                y,
                                seed: rng.next_u32() as u64,
                            },
                        );
                    }
                }
            }
        }
    }
    // `draw_mask` is a no-op unless the painter is filling.
    let data = rng.bytes(10 * 7 * ColorFormat::Xbgr8.bytes());
    let backing_c = Pair::new("no fill mask".into(), 8, 7, 10, ColorFormat::Xbgr8, &data);
    let mut backing_rust = Image::from_const_buffer(8, 7, 10, ColorFormat::Xbgr8, &data).unwrap();
    let painter_c = unsafe { oracle_painter_create(backing_c.c) };
    unsafe { oracle_painter_set(painter_c, 0, 0, 0, 0, 0xFFFF_FFFF) };
    let mut painter_rust = Painter::new(&mut backing_rust);
    painter_rust.fill = false;
    painter_rust.fill_color = 0xFFFF_FFFF;
    let mask_data = rng.bytes(6 * 3);
    let mask_rust = Image::from_const_buffer(4, 3, 6, ColorFormat::L8, &mask_data).unwrap();
    let mask_c = unsafe {
        oracle_image_from_buffer(4, 3, 6, format_raw(ColorFormat::L8), mask_data.as_ptr())
    };
    painter_rust.draw_mask(&mask_rust, 0, 0);
    unsafe { oracle_painter_draw_mask(painter_c, mask_c, 0, 0) };
    unsafe {
        oracle_image_destroy(mask_c);
        oracle_painter_destroy(painter_c);
    }
    assert_eq!(
        unsafe { snapshot_c(backing_c.c) },
        snapshot_rust(&backing_rust)
    );
}
