//! Differential tests for the palette exporters against `image/export.c`.

mod common;

use common::*;
use util_image::{palette_export_act, palette_export_riff};

fn c_export_riff(colors: &[u16]) -> Option<Vec<u8>> {
    let mut data = std::ptr::null_mut();
    let mut size = 0usize;
    let ok = unsafe { oracle_export_riff(colors.as_ptr(), colors.len(), &mut data, &mut size) };
    if ok == 0 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, size).to_vec() };
    unsafe { oracle_free(data.cast()) };
    Some(bytes)
}

fn c_export_act(colors: &[u16]) -> Option<Vec<u8>> {
    let mut data = std::ptr::null_mut();
    let mut size = 0usize;
    let ok = unsafe { oracle_export_act(colors.as_ptr(), colors.len(), &mut data, &mut size) };
    if ok == 0 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, size).to_vec() };
    unsafe { oracle_free(data.cast()) };
    Some(bytes)
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

#[test]
fn riff_matches_c() {
    let mut rng = Rng::new(0xF000_0001);
    for entries in [0usize, 1, 2, 5, 16, 256] {
        let colors: Vec<u16> = rng
            .u32s(entries)
            .into_iter()
            .map(|value| value as u16)
            .collect();
        let mut rust = Vec::new();
        palette_export_riff(&mut rust, &colors).expect("Rust RIFF");
        let c = c_export_riff(&colors).expect("C RIFF");
        assert_eq!(rust, c, "RIFF entries {entries}");
    }
}

#[test]
fn riff_layout_is_exact() {
    let colors = [0x001F, 0x03E0, 0x7C00, 0x7FFF];
    let mut bytes = Vec::new();
    palette_export_riff(&mut bytes, &colors).expect("RIFF");
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(read_u32(&bytes, 4) as usize, bytes.len() - 8);
    assert_eq!(&bytes[8..12], b"PAL ");
    assert_eq!(&bytes[12..16], b"data");
    assert_eq!(read_u32(&bytes, 16) as usize, 4 + 4 * colors.len());
    assert_eq!(read_u16(&bytes, 20), 0x0300);
    assert_eq!(read_u16(&bytes, 22) as usize, colors.len());
    let expected: &[u8] = &[
        0xFF, 0x00, 0x00, 0x00, // red
        0x00, 0xFF, 0x00, 0x00, // green
        0x00, 0x00, 0xFF, 0x00, // blue
        0xFF, 0xFF, 0xFF, 0x00, // white
    ];
    assert_eq!(&bytes[24..], expected);
    assert_eq!(bytes.len(), 24 + 4 * colors.len());
}

#[test]
fn act_matches_c() {
    let mut rng = Rng::new(0xF000_0002);
    for entries in [0usize, 1, 3, 64, 255, 256] {
        let colors: Vec<u16> = rng
            .u32s(entries)
            .into_iter()
            .map(|value| value as u16)
            .collect();
        let mut rust = Vec::new();
        palette_export_act(&mut rust, &colors).expect("Rust ACT");
        let c = c_export_act(&colors).expect("C ACT");
        assert_eq!(rust, c, "ACT entries {entries}");
        assert_eq!(rust.len(), 768);
    }
}

#[test]
fn oversized_palettes_fail_like_c() {
    for entries in [257usize, 300, 0x1_0000] {
        let colors = vec![0u16; entries];
        assert!(palette_export_act(&mut Vec::new(), &colors).is_err());
        assert!(c_export_act(&colors).is_none());
    }
    let colors = vec![0u16; 0x1_0000];
    assert!(palette_export_riff(&mut Vec::new(), &colors).is_err());
    assert!(c_export_riff(&colors).is_none());
}

#[test]
fn act_layout_is_exact() {
    let colors = [0x001F, 0x03E0, 0x7C00];
    let mut bytes = Vec::new();
    palette_export_act(&mut bytes, &colors).expect("ACT");
    assert_eq!(bytes.len(), 768);
    assert_eq!(&bytes[0..9], &[0xFF, 0, 0, 0, 0xFF, 0, 0, 0, 0xFF]);
    assert!(bytes[9..].iter().all(|&byte| byte == 0));
}
