//! Shared FFI declaration and comparison helpers for the C oracle.

#![allow(dead_code)]

use std::ffi::CString;
use std::os::raw::{c_char, c_void};

use util_image::{ColorFormat, Image};

#[repr(C)]
pub struct CImage {
    _private: [u8; 0],
}

#[repr(C)]
pub struct CPainter {
    _private: [u8; 0],
}

unsafe extern "C" {
    pub fn oracle_image_create(width: u32, height: u32, stride: u32, format: i32) -> *mut CImage;
    pub fn oracle_image_from_buffer(
        width: u32,
        height: u32,
        stride: u32,
        format: i32,
        pixels: *const u8,
    ) -> *mut CImage;
    pub fn oracle_image_convert(image: *const CImage, format: i32) -> *mut CImage;
    pub fn oracle_image_destroy(image: *mut CImage);
    pub fn oracle_image_width(image: *const CImage) -> u32;
    pub fn oracle_image_height(image: *const CImage) -> u32;
    pub fn oracle_image_stride(image: *const CImage) -> u32;
    pub fn oracle_image_depth(image: *const CImage) -> u32;
    pub fn oracle_image_format(image: *const CImage) -> i32;
    pub fn oracle_image_pal_size(image: *const CImage) -> u32;
    pub fn oracle_image_palette(image: *const CImage, index: u32) -> u32;
    pub fn oracle_image_data(image: *const CImage) -> *const u8;
    pub fn oracle_image_data_size(image: *const CImage) -> usize;

    pub fn oracle_get_pixel_raw(image: *const CImage, x: u32, y: u32) -> u32;
    pub fn oracle_get_pixel(image: *const CImage, x: u32, y: u32) -> u32;
    pub fn oracle_set_pixel_raw(image: *mut CImage, x: u32, y: u32, color: u32);
    pub fn oracle_set_pixel(image: *mut CImage, x: u32, y: u32, color: u32);
    pub fn oracle_set_palette_size(image: *mut CImage, count: u32);
    pub fn oracle_set_palette_entry(image: *mut CImage, index: u32, color: u32);

    pub fn oracle_blit(image: *mut CImage, source: *const CImage, x: i32, y: i32);
    pub fn oracle_composite(image: *mut CImage, source: *const CImage, x: i32, y: i32);
    pub fn oracle_composite_alpha(
        image: *mut CImage,
        source: *const CImage,
        x: i32,
        y: i32,
        alpha: f32,
    );
    pub fn oracle_color_convert(color: u32, from: i32, to: i32) -> u32;
    pub fn oracle_image_color_convert(color: u32, image: *const CImage, to: i32) -> u32;
    pub fn oracle_mix_argb8(color_a: u32, color_b: u32) -> u32;

    pub fn oracle_painter_create(backing: *mut CImage) -> *mut CPainter;
    pub fn oracle_painter_destroy(painter: *mut CPainter);
    pub fn oracle_painter_set(
        painter: *mut CPainter,
        blend: i32,
        fill: i32,
        stroke_width: u32,
        stroke_color: u32,
        fill_color: u32,
    );
    pub fn oracle_painter_fill_color(painter: *const CPainter) -> u32;
    pub fn oracle_painter_stroke_color(painter: *const CPainter) -> u32;
    pub fn oracle_painter_draw_rectangle(
        painter: *mut CPainter,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    );
    pub fn oracle_painter_draw_line(painter: *mut CPainter, x1: i32, y1: i32, x2: i32, y2: i32);
    pub fn oracle_painter_draw_circle(painter: *mut CPainter, x: i32, y: i32, diameter: i32);
    pub fn oracle_painter_draw_mask(painter: *mut CPainter, mask: *const CImage, x: i32, y: i32);

    pub fn oracle_is_png(data: *const u8, size: usize) -> u8;
    pub fn oracle_save_png(image: *const CImage, out: *mut *mut u8, size: *mut usize) -> u8;
    pub fn oracle_load_png(data: *const u8, size: usize) -> *mut CImage;
    pub fn oracle_load_file(path: *const c_char) -> *mut CImage;
    pub fn oracle_save_file(image: *const CImage, path: *const c_char, format: *const c_char)
    -> u8;
    pub fn oracle_free(pointer: *mut c_void);

    pub fn oracle_export_riff(
        colors: *const u16,
        entries: usize,
        out: *mut *mut u8,
        size: *mut usize,
    ) -> u8;
    pub fn oracle_export_act(
        colors: *const u16,
        entries: usize,
        out: *mut *mut u8,
        size: *mut usize,
    ) -> u8;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub depth: u32,
    pub format: i32,
    pub pal_size: u32,
    pub palette: Vec<u32>,
    pub data: Vec<u8>,
}

/// Captures the fields of a C image. The palette is only read when `pal_size` is non-zero because
/// non-paletted images keep `palette == NULL` and a freshly created palette is uninitialized.
///
/// # Safety
///
/// `image` must be a live pointer returned by the oracle.
pub unsafe fn snapshot_c(image: *const CImage) -> Snapshot {
    unsafe {
        let pal_size = oracle_image_pal_size(image);
        let mut palette = Vec::new();
        if pal_size > 0 {
            for index in 0..pal_size {
                palette.push(oracle_image_palette(image, index));
            }
        }
        let data_size = oracle_image_data_size(image);
        let data = if data_size == 0 {
            Vec::new()
        } else {
            // SAFETY: the oracle promises `data_size` readable bytes.
            std::slice::from_raw_parts(oracle_image_data(image), data_size).to_vec()
        };
        Snapshot {
            width: oracle_image_width(image),
            height: oracle_image_height(image),
            stride: oracle_image_stride(image),
            depth: oracle_image_depth(image),
            format: oracle_image_format(image),
            pal_size,
            palette,
            data,
        }
    }
}

pub fn snapshot_rust(image: &Image) -> Snapshot {
    Snapshot {
        width: image.width(),
        height: image.height(),
        stride: image.stride(),
        depth: image.depth() as u32,
        format: image.format() as i32,
        pal_size: image.pal_size(),
        palette: image.palette_entries().to_vec(),
        data: image.data().to_vec(),
    }
}

pub fn format_raw(format: ColorFormat) -> i32 {
    format as i32
}

pub fn c_string(value: &str) -> CString {
    CString::new(value).expect("path without NUL")
}

/// xorshift generator shared by the differential tests so C and Rust see identical data.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    pub fn range(&mut self, bound: u32) -> u32 {
        if bound == 0 {
            0
        } else {
            self.next_u32() % bound
        }
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next_u32() as u8).collect()
    }

    pub fn u32s(&mut self, len: usize) -> Vec<u32> {
        (0..len).map(|_| self.next_u32()).collect()
    }
}
