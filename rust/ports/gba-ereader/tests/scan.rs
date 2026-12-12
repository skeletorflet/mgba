//! Round-trip tests for the host-side e-Reader scanner: a rendered dot-code image must decode
//! back to the raw block stream it was made from, and feeding that stream to the emulator must
//! reproduce the dots the original card produces.

use gba_ereader::Ereader;
use gba_ereader::dotcode;
use gba_ereader::scan::Scan;

fn raw_card(blocks: usize) -> Vec<u8> {
    (0..blocks * 104)
        .map(|index| ((index * 37 + 11) & 0xFF) as u8)
        .collect()
}

fn scan_image(card: &[u8]) -> Scan {
    let image = dotcode::render_card(card, 1)
        .expect("render")
        .with_margin(12);
    let mut scan = Scan::load_image_gray(
        &image.pixels,
        image.width as u32,
        image.height as u32,
        image.width as u32,
    );
    assert!(
        scan.scan_card(),
        "scan failed: anchors {} blocks {}",
        scan.anchors().len(),
        scan.blocks().len()
    );
    scan
}

#[test]
fn generated_dotcode_round_trips() {
    let card = raw_card(18);
    let scan = scan_image(&card);
    assert_eq!(scan.anchors().len(), 38);
    assert_eq!(scan.blocks().len(), 18);
    let raw = scan.raw_card(true).expect("all dot groups must decode");
    assert_eq!(raw, card);
}

#[test]
fn generated_binary_card_matches_direct_scan() {
    // A binary card is interleaved by the dot-code tool; the decoder recovers the raw block
    // stream, and both inputs must produce the same emulator dots.
    for (length, raw_length) in [(1344, 1872), (2112, 2912)] {
        let binary: Vec<u8> = (0..length)
            .map(|index| ((index * 29 + 7) & 0xFF) as u8)
            .collect();
        let raw = dotcode::raw_from_binary(&binary).expect("raw");
        assert_eq!(raw.len(), raw_length);
        let scan = scan_image(&binary);
        let decoded = scan.raw_card(true).expect("decode");
        assert_eq!(decoded, raw);

        let mut from_binary = Ereader::new();
        from_binary.scan(&binary);
        let mut from_raw = Ereader::new();
        from_raw.scan(&decoded);
        assert_eq!(from_binary.dots, from_raw.dots);
    }
}

#[test]
fn raw_card_sizes_are_rendered_and_checked() {
    // The 28-block raw stream and its 2112-byte binary source both render.
    assert!(dotcode::render_card(&raw_card(28), 1).is_some());
    assert!(dotcode::render_card(&raw_card(17), 1).is_some());
    assert_eq!(dotcode::raw_from_binary(&raw_card(28)).unwrap().len(), 2912);
    assert_eq!(dotcode::raw_from_binary(&raw_card(18)).unwrap().len(), 1872);
    assert!(dotcode::render_card(&[], 1).is_none());
    assert!(dotcode::render_card(&[0; 100], 1).is_none());
}

fn rotate90(image: &dotcode::DotcodeImage) -> dotcode::DotcodeImage {
    let width = image.height;
    let height = image.width;
    let mut pixels = vec![0u8; width * height];
    for y in 0..image.height {
        for x in 0..image.width {
            pixels[x * width + (image.height - 1 - y)] = image.pixels[y * image.width + x];
        }
    }
    dotcode::DotcodeImage {
        width,
        height,
        pixels,
    }
}

fn mirror(image: &dotcode::DotcodeImage) -> dotcode::DotcodeImage {
    let mut pixels = image.pixels.clone();
    for y in 0..image.height {
        let row = &mut pixels[y * image.width..(y + 1) * image.width];
        row.reverse();
    }
    dotcode::DotcodeImage {
        width: image.width,
        height: image.height,
        pixels,
    }
}

fn scan_dotcode(image: &dotcode::DotcodeImage) -> Scan {
    let mut scan = Scan::load_image_gray(
        &image.pixels,
        image.width as u32,
        image.height as u32,
        image.width as u32,
    );
    assert!(
        scan.scan_card(),
        "scan failed: anchors {} blocks {}",
        scan.anchors().len(),
        scan.blocks().len()
    );
    scan
}

#[test]
fn rotated_and_mirrored_cards_detect_like_c() {
    // The C scanner's block order comes from `qsort`ing equal sector ids; a rotated synthetic
    // card repeats those ids, so the decoded byte order is implementation-defined. Detection is
    // not: every orientation must find the same 38 anchors and 18 blocks (the differential test
    // compares the full block set against C), and a mirrored card decodes exactly.
    let card = raw_card(18);
    let image = dotcode::render_card(&card, 1)
        .expect("render")
        .with_margin(12);
    let mut rotated = image.clone();
    for turn in 0..4 {
        if turn != 0 {
            rotated = rotate90(&rotated);
        }
        let scan = scan_dotcode(&rotated);
        assert_eq!(scan.anchors().len(), 38, "rotation {turn}");
        assert_eq!(scan.blocks().len(), 18, "rotation {turn}");
    }
    let mut mirrored = mirror(&image);
    let decoded = scan_dotcode(&mirrored)
        .raw_card(true)
        .expect("mirror decode");
    assert_eq!(decoded, card);
    mirrored = mirror(&rotate90(&image));
    assert_eq!(
        scan_dotcode(&mirrored).anchor_threshold,
        scan_dotcode(&rotate90(&image)).anchor_threshold
    );
}

fn bmp_24(image: &dotcode::DotcodeImage) -> Vec<u8> {
    let stride = (image.width * 3).div_ceil(4) * 4;
    let file_size = 54 + stride * image.height;
    let mut bmp = Vec::with_capacity(file_size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(file_size as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&54u32.to_le_bytes());
    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&(image.width as i32).to_le_bytes());
    bmp.extend_from_slice(&(image.height as i32).to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&24u16.to_le_bytes());
    bmp.extend_from_slice(&[0; 24]);
    for y in (0..image.height).rev() {
        let start = bmp.len();
        for x in 0..image.width {
            let gray = image.pixels[y * image.width + x];
            bmp.extend_from_slice(&[gray, gray, gray]);
        }
        bmp.resize(start + stride, 0);
    }
    bmp
}

#[test]
fn png_bmp_rgb_rgba_and_gray_loaders_agree() {
    let card = raw_card(18);
    let image = dotcode::render_card(&card, 1)
        .expect("render")
        .with_margin(12);
    let expected = card;

    let mut from_png = Scan::load_image_bytes(&image.to_png()).expect("png");
    assert!(from_png.scan_card());
    assert_eq!(from_png.raw_card(true).unwrap(), expected);

    let mut from_bmp = Scan::load_image_bytes(&bmp_24(&image)).expect("bmp");
    assert!(from_bmp.scan_card());
    assert_eq!(from_bmp.raw_card(true).unwrap(), expected);

    let mut gray = Scan::load_image_gray(
        &image.pixels,
        image.width as u32,
        image.height as u32,
        image.width as u32,
    );
    assert!(gray.scan_card());
    assert_eq!(gray.raw_card(true).unwrap(), expected);

    // The C loaders take the third channel of every pixel; equal RGB channels keep that exact.
    let mut rgb = Vec::with_capacity(image.pixels.len() * 3);
    for &value in &image.pixels {
        rgb.extend_from_slice(&[value, value, value]);
    }
    let mut from_rgb = Scan::load_image_rgb(
        &rgb,
        image.width as u32,
        image.height as u32,
        image.width as u32 * 3,
    );
    assert!(from_rgb.scan_card());
    assert_eq!(from_rgb.raw_card(true).unwrap(), expected);

    let mut rgba = Vec::with_capacity(image.pixels.len() * 4);
    for &value in &image.pixels {
        rgba.extend_from_slice(&[value, value, value, 0xFF]);
    }
    let mut from_rgba = Scan::load_image_rgba(
        &rgba,
        image.width as u32,
        image.height as u32,
        image.width as u32 * 4,
    );
    assert!(from_rgba.scan_card());
    assert_eq!(from_rgba.raw_card(true).unwrap(), expected);
}
