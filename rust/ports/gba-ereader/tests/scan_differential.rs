//! Differential test for the host-side scanner against `src/gba/cart/ereader.c`.
//!
//! Both implementations receive the same already-downsampled grayscale buffer (the only
//! frontend-specific part is the scaler), run the full `EReaderScanCard` pipeline and serialise
//! their anchor and block state into the canonical layout `tests/support/scan_oracle.c` defines.

use std::ffi::{c_int, c_void};

use gba_ereader::dotcode;
use gba_ereader::scan::Scan;

unsafe extern "C" {
    fn oracle_scan_create(width: u32, height: u32) -> *mut c_void;
    fn oracle_scan_destroy(scan: *mut c_void);
    fn oracle_scan_set_buffer(scan: *mut c_void, pixels: *const u8, width: u32, height: u32);
    fn oracle_scan_card(scan: *mut c_void) -> c_int;
    fn oracle_scan_snapshot(scan: *const c_void, out: *mut u8, size: usize) -> usize;
}

fn raw_card(blocks: usize) -> Vec<u8> {
    (0..blocks * 104)
        .map(|index| ((index * 53 + 19) & 0xFF) as u8)
        .collect()
}

fn padded_card(card: &[u8]) -> (Vec<u8>, u32, u32) {
    let image = dotcode::render_card(card, 1)
        .expect("render")
        .with_margin(12);
    (image.pixels, image.width as u32, image.height as u32)
}

fn rotate90(pixels: &[u8], width: usize, height: usize) -> (Vec<u8>, usize, usize) {
    let (rotated_width, rotated_height) = (height, width);
    let mut rotated = vec![0u8; rotated_width * rotated_height];
    for y in 0..height {
        for x in 0..width {
            rotated[x * rotated_width + (height - 1 - y)] = pixels[y * width + x];
        }
    }
    (rotated, rotated_width, rotated_height)
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_f32(out: &mut Vec<u8>, value: f32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn rust_snapshot(scan: &Scan) -> Vec<u8> {
    let mut out = Vec::new();
    push_u32(&mut out, scan.width);
    push_u32(&mut out, scan.height);
    push_u32(&mut out, scan.scale);
    out.push(scan.min);
    out.push(scan.max);
    out.push(scan.mean);
    out.push(scan.anchor_threshold);
    push_u32(&mut out, scan.anchors().len() as u32);
    for anchor in scan.anchors() {
        for value in [
            anchor.x,
            anchor.y,
            anchor.top,
            anchor.bottom,
            anchor.left,
            anchor.right,
        ] {
            push_f32(&mut out, value);
        }
        push_u32(&mut out, anchor.neighbors.len() as u32);
        for &neighbor in &anchor.neighbors {
            push_u32(&mut out, neighbor as u32);
        }
    }
    push_u32(&mut out, scan.blocks().len() as u32);
    for block in scan.blocks() {
        for value in block.x {
            push_f32(&mut out, value);
        }
        for value in block.y {
            push_f32(&mut out, value);
        }
        out.extend_from_slice(&block.raw_dots);
        for &value in &block.histogram {
            push_u32(&mut out, value);
        }
        out.push(block.threshold);
        out.push(block.min);
        out.push(block.max);
        push_u32(&mut out, block.errors);
        push_u32(&mut out, block.missing);
        push_u32(&mut out, block.extra);
        out.push(u8::from(block.h_flip));
        out.push(u8::from(block.v_flip));
        out.extend(block.dots.iter().map(|&dot| u8::from(dot)));
        out.extend_from_slice(&block.id.to_le_bytes());
        out.extend_from_slice(&block.next.to_le_bytes());
    }
    out
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn c_snapshot(scan: *mut c_void) -> Vec<u8> {
    // SAFETY: `scan` is a live `EReaderScan` from `oracle_scan_create`.
    let needed = unsafe { oracle_scan_snapshot(scan, std::ptr::null_mut(), 0) };
    let mut out = vec![0u8; needed];
    // SAFETY: the buffer is exactly the size the C function asked for.
    let written = unsafe { oracle_scan_snapshot(scan, out.as_mut_ptr(), out.len()) };
    assert_eq!(written, needed);
    out
}

/// Runs both implementations on the same already-downsampled buffer and returns the Rust scan
/// plus the C snapshot.
fn run(label: &str, pixels: &[u8], width: u32, height: u32) -> (Scan, Vec<u8>) {
    let source = Scan::load_image_gray(pixels, width, height, width);
    let buffer = source.buffer;
    let (width, height) = (source.width, source.height);
    let mut rust = Scan::from_scaled_gray(&buffer, width, height);
    assert!(
        rust.scan_card(),
        "{label}: Rust scan found {} anchors / {} blocks",
        rust.anchors().len(),
        rust.blocks().len()
    );

    // SAFETY: every call follows the oracle's documented ownership: create, set the buffer,
    // run the card, snapshot, destroy.
    let expected = unsafe {
        let c_scan = oracle_scan_create(width, height);
        assert!(!c_scan.is_null());
        oracle_scan_set_buffer(c_scan, buffer.as_ptr(), width, height);
        let c_ok = oracle_scan_card(c_scan) != 0;
        assert!(c_ok, "{label}: C scan failed");
        let snapshot = c_snapshot(c_scan);
        oracle_scan_destroy(c_scan);
        snapshot
    };
    (rust, expected)
}

fn first_difference(expected: &[u8], actual: &[u8]) -> usize {
    expected
        .iter()
        .zip(actual.iter())
        .position(|(a, b)| a != b)
        .unwrap_or(expected.len().min(actual.len()))
}

fn compare(label: &str, pixels: &[u8], width: u32, height: u32) {
    let (rust, expected) = run(label, pixels, width, height);
    let actual = rust_snapshot(&rust);
    let first = first_difference(&expected, &actual);
    assert!(
        first == expected.len() && expected.len() == actual.len(),
        "{label}: snapshot differs at byte {first} (C {} bytes, Rust {} bytes)",
        expected.len(),
        actual.len()
    );
}

/// Splits a snapshot into its header+anchors prefix and its 3669-byte blocks.
fn snapshot_parts(snapshot: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let anchors = read_u32(snapshot, 16) as usize;
    let mut offset = 20;
    for _ in 0..anchors {
        let neighbors = read_u32(snapshot, offset + 24) as usize;
        offset += 28 + 4 * neighbors;
    }
    let count = read_u32(snapshot, offset) as usize;
    let prefix = snapshot[..offset + 4].to_vec();
    let blocks = (0..count)
        .map(|index| snapshot[offset + 4 + index * 3669..offset + 4 + (index + 1) * 3669].to_vec())
        .collect();
    (prefix, blocks)
}

/// Block order is `qsort`'s order of equal ids; a rotated synthetic card can repeat an id, and
/// qsort's tie order is implementation-defined. Everything else must match exactly.
fn compare_unordered(label: &str, pixels: &[u8], width: u32, height: u32) {
    let (rust, expected) = run(label, pixels, width, height);
    let actual = rust_snapshot(&rust);
    let (expected_prefix, mut expected_blocks) = snapshot_parts(&expected);
    let (actual_prefix, mut actual_blocks) = snapshot_parts(&actual);
    assert_eq!(
        expected_prefix, actual_prefix,
        "{label}: header or anchor state differs"
    );
    expected_blocks.sort_unstable();
    actual_blocks.sort_unstable();
    assert_eq!(
        expected_blocks, actual_blocks,
        "{label}: decoded block set differs"
    );
}

#[test]
fn scanner_state_matches_c_for_generated_cards() {
    for (label, card) in [
        ("18-block raw", raw_card(18)),
        ("28-block raw", raw_card(28)),
        (
            "18-block binary",
            (0..1344)
                .map(|index| ((index * 11 + 3) & 0xFF) as u8)
                .collect(),
        ),
    ] {
        let (pixels, width, height) = padded_card(&card);
        compare(label, &pixels, width, height);
    }
}

#[test]
fn scanner_state_matches_c_for_rotated_cards() {
    let (pixels, width, height) = padded_card(&raw_card(18));
    let (mut pixels, mut width, mut height) = (pixels, width as usize, height as usize);
    for turn in 1..=4 {
        (pixels, width, height) = rotate90(&pixels, width, height);
        compare_unordered(
            &format!("rotation {turn}"),
            &pixels,
            width as u32,
            height as u32,
        );
    }
}
