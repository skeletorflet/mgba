//! Font metrics and text drawing tests.
//!
//! `image/font.c` is FreeType-only and is not compiled into the oracle, so these tests pin the
//! port's own contract: 26.6 fixed-point metrics, alignment placement, line splitting and glyph
//! coverage.

use std::path::PathBuf;

use util_image::{Alignment, ColorFormat, FONT_FRACT_BITS, Font, Image, Painter};

fn font_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../res/fceux.ttf")
}

fn open_font() -> Font {
    Font::open(font_path()).expect("bundled test font")
}

fn painted_bounds(image: &Image) -> Option<(u32, u32, u32, u32)> {
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0;
    let mut max_y = 0;
    let mut found = false;
    for y in 0..image.height() {
        for x in 0..image.width() {
            if image.get_pixel_raw(x, y) != 0 {
                found = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    found.then_some((min_x, min_y, max_x, max_y))
}

fn draw_text(text: &str, alignment: Alignment) -> Image {
    let font = open_font();
    let mut image = Image::new(220, 100, ColorFormat::Argb8).expect("image");
    let mut painter = Painter::new(&mut image);
    painter.font = Some(&font);
    painter.fill = true;
    painter.fill_color = 0xFFFF_FFFF;
    painter.draw_text(text, 100, 20, alignment);
    image
}

#[test]
fn opens_and_measures() {
    let font = open_font();
    assert_eq!(font.size(), 8 << FONT_FRACT_BITS);
    assert_eq!(font.span_width(""), 0);

    let (rest, metrics) = font.run_metrics("Hello");
    assert!(rest.is_none());
    assert!(metrics.width > 0);
    assert!(metrics.height > 0);
    assert!(metrics.baseline > 0);
    assert!(metrics.baseline < metrics.height);
    assert_eq!(metrics.width, font.span_width("Hello"));

    let long = font.run_metrics("Hello, world!");
    assert!(long.1.width > metrics.width);

    let (rest, first) = font.run_metrics("Hello\nWorld");
    assert_eq!(rest, Some("World"));
    assert_eq!(first.width, metrics.width);

    let (rest, second) = font.run_metrics(rest.expect("remainder"));
    assert!(rest.is_none());
    assert!(second.width > 0);

    let (rest, _) = font.run_metrics("tail\n");
    assert_eq!(rest, Some(""));

    let single = font.text_box_size("Hello", 0);
    assert_eq!(single.width, metrics.width);
    assert_eq!(single.height, metrics.height);

    let spaced = font.text_box_size("Hello", 4);
    assert_eq!(spaced.width, metrics.width);
    assert_eq!(spaced.height, metrics.height + 4);

    let two_lines = font.text_box_size("Hello\nWorld", 0);
    assert_eq!(two_lines.height, 2 * metrics.height);
    assert_eq!(two_lines.width, metrics.width.max(second.width));

    // A trailing newline measures the empty line after it, matching the C do/while.
    let trailing = font.text_box_size("Hello\n", 0);
    assert_eq!(trailing.height, 2 * metrics.height);
}

#[test]
fn size_changes_metrics() {
    let mut font = open_font();
    let large = font.run_metrics("Wg").1;
    font.set_size(4 << FONT_FRACT_BITS);
    assert_eq!(font.size(), 4 << FONT_FRACT_BITS);
    let small = font.run_metrics("Wg").1;
    assert!(small.height < large.height);
    assert!(small.width < large.width);
    assert!(small.baseline < large.baseline);
    font.set_size(16 << FONT_FRACT_BITS);
    let larger = font.run_metrics("Wg").1;
    assert!(larger.width > large.width);
}

#[test]
fn loads_from_bytes_and_rejects_garbage() {
    let data = std::fs::read(font_path()).expect("read font");
    let from_bytes = Font::from_bytes(data).expect("font from bytes");
    let from_file = open_font();
    assert_eq!(
        from_bytes.run_metrics("Metrics"),
        from_file.run_metrics("Metrics")
    );
    assert!(Font::from_bytes(vec![0, 1, 2, 3]).is_err());
    assert!(Font::open(font_path().with_extension("missing")).is_err());
}

#[test]
fn draws_visible_glyphs() {
    let image = draw_text("Hello", Alignment::LEFT.or(Alignment::TOP));
    let (min_x, min_y, max_x, max_y) = painted_bounds(&image).expect("painted pixels");
    assert!(min_x >= 100, "left alignment starts at x");
    assert!(max_x < 220);
    assert!(max_y > min_y + 3, "glyph pixels span rows");
    assert!((min_y as i32 - 20).abs() < 30, "top alignment near y");

    let mut full_alpha = 0;
    let mut partial = 0;
    for y in 0..image.height() {
        for x in 0..image.width() {
            let alpha = image.get_pixel(x, y) >> 24;
            if alpha == 0xFF {
                full_alpha += 1;
            } else if alpha != 0 {
                partial += 1;
            }
        }
    }
    assert!(full_alpha > 10, "glyphs have fully covered pixels");
    assert!(partial > 0, "coverage includes antialiased edges");
}

#[test]
fn horizontal_alignment_shifts_text() {
    let left = draw_text("Hello", Alignment::LEFT.or(Alignment::TOP));
    let centered = draw_text("Hello", Alignment::HCENTER.or(Alignment::TOP));
    let right = draw_text("Hello", Alignment::RIGHT.or(Alignment::TOP));
    let left_bounds = painted_bounds(&left).expect("left");
    let center_bounds = painted_bounds(&centered).expect("center");
    let right_bounds = painted_bounds(&right).expect("right");
    let width = open_font().span_width("Hello");
    let shifted = |fixed: i32| -((fixed + 63) >> 6);
    assert_eq!(right_bounds.0 as i32 - left_bounds.0 as i32, shifted(width));
    assert_eq!(
        center_bounds.0 as i32 - left_bounds.0 as i32,
        shifted(width >> 1)
    );
}

#[test]
fn vertical_alignment_places_baseline() {
    let top = draw_text("Hg", Alignment::LEFT.or(Alignment::TOP));
    let baseline = draw_text("Hg", Alignment::LEFT.or(Alignment::BASELINE));
    let top_bounds = painted_bounds(&top).expect("top");
    let baseline_bounds = painted_bounds(&baseline).expect("baseline");
    let font = open_font();
    let ascender = {
        let (_, metrics) = font.run_metrics("Hg");
        metrics.baseline
    };
    // Baseline alignment starts at y; top alignment starts one ascender lower.
    let ascender_px = ascender >> FONT_FRACT_BITS;
    assert!(top_bounds.1 as i32 > baseline_bounds.1 as i32);
    assert!(top_bounds.1 as i32 - baseline_bounds.1 as i32 > ascender_px / 2);
}

#[test]
fn multi_line_and_stroke() {
    let two = draw_text("Hi\nHi", Alignment::LEFT.or(Alignment::TOP));
    let one = draw_text("Hi", Alignment::LEFT.or(Alignment::TOP));
    let two_bounds = painted_bounds(&two).expect("two lines");
    let one_bounds = painted_bounds(&one).expect("one line");
    assert!(two_bounds.3 > one_bounds.3 + 5);

    let font = open_font();
    let mut image = Image::new(160, 80, ColorFormat::Argb8).expect("image");
    let mut painter = Painter::new(&mut image);
    painter.font = Some(&font);
    painter.fill = true;
    painter.stroke_width = 2;
    painter.stroke_color = 0xFFFF_0000;
    painter.fill_color = 0xFFFF_FFFF;
    painter.draw_text("O", 30, 30, Alignment::LEFT.or(Alignment::TOP));
    let mut red = 0;
    let mut white = 0;
    for y in 0..image.height() {
        for x in 0..image.width() {
            let pixel = image.get_pixel(x, y);
            if pixel >> 24 > 0 {
                if pixel & 0x00FF_FFFF == 0x00FF_0000 {
                    red += 1;
                } else if pixel & 0x00FF_FFFF == 0x00FF_FFFF {
                    white += 1;
                }
            }
        }
    }
    assert!(white > 0, "fill pass paints the glyph");
    assert!(red > 0, "stroke pass paints around the glyph");
}

#[test]
fn painter_without_font_is_a_noop() {
    let mut image = Image::new(32, 32, ColorFormat::Argb8).expect("image");
    let mut painter = Painter::new(&mut image);
    painter.fill = true;
    painter.fill_color = 0xFFFF_FFFF;
    painter.draw_text("Hello", 0, 0, Alignment::LEFT.or(Alignment::TOP));
    assert!(image.data().iter().all(|&byte| byte == 0));
}
