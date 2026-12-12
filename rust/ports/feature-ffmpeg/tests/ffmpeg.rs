//! End-to-end tests for the encoder/decoder/scaler port.
//!
//! Run from the crate directory with the SDK DLLs on PATH:
//!
//! ```text
//! PATH="$PWD/../../vendor/ffmpeg/bin:$PATH" cargo test
//! ```

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use feature_ffmpeg::{ColorFormat, Decoder, Encoder, Error, Scaler, quality_flags, scale};

const WIDTH: u32 = 240;
const HEIGHT: u32 = 160;
const FRAME_COUNT: u32 = 10;
const RGB565_STRIDE: usize = (WIDTH as usize) * 2;

struct TempFile {
    path: PathBuf,
}

impl TempFile {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "feature-ffmpeg-{}-{tag}-{counter}.mkv",
            std::process::id()
        ));
        Self { path }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A synthetic 240x160 RGB565 frame: a moving colour gradient with a few high-contrast
/// blocks so a lossy codec has something real to encode.
fn rgb565_frame(index: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((WIDTH * HEIGHT) as usize * 2);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let r = (x * 31 / (WIDTH - 1)) as u16;
            let g = (y * 63 / (HEIGHT - 1)) as u16;
            let b = ((x + y + index * 8) & 31) as u16;
            let (r, g, b) = if (x / 24 + y / 24) % 3 == 0 {
                ((r + 16) & 31, (g + 32) & 63, (b + 16) & 31)
            } else {
                (r, g, b)
            };
            let pixel = (r << 11) | (g << 5) | b;
            data.extend_from_slice(&pixel.to_le_bytes());
        }
    }
    data
}

fn expand_rgb565(pixel: u16) -> [u8; 3] {
    let r = (pixel >> 11) & 0x1f;
    let g = (pixel >> 5) & 0x3f;
    let b = pixel & 0x1f;
    [
        ((r << 3) | (r >> 2)) as u8,
        ((g << 2) | (g >> 4)) as u8,
        ((b << 3) | (b >> 2)) as u8,
    ]
}

fn psnr_rgb565(expected: &[u8], actual: &[u8]) -> f64 {
    assert_eq!(expected.len(), actual.len());
    let mut squared_error = 0.0_f64;
    let mut samples = 0_u64;
    for (expected, actual) in expected
        .as_chunks::<2>()
        .0
        .iter()
        .zip(actual.as_chunks::<2>().0)
    {
        let expected = expand_rgb565(u16::from_le_bytes(*expected));
        let actual = expand_rgb565(u16::from_le_bytes(*actual));
        for channel in 0..3 {
            let difference = f64::from(expected[channel]) - f64::from(actual[channel]);
            squared_error += difference * difference;
            samples += 1;
        }
    }
    let mse = squared_error / samples as f64;
    if mse == 0.0 {
        return f64::INFINITY;
    }
    10.0 * (255.0_f64 * 255.0 / mse).log10()
}

fn encode(name: &str, codec: &str, bitrate: i32) -> TempFile {
    let file = TempFile::new(name);
    let mut encoder = Encoder::new();
    encoder.set_video(Some(codec), bitrate, 0).unwrap();
    encoder
        .set_audio(None, 0)
        .expect("audio has no effect on the test");
    encoder.set_container(Some("matroska")).unwrap();
    encoder.set_input_format(ColorFormat::Rgb565).unwrap();
    encoder.set_dimensions(WIDTH, HEIGHT);
    encoder.set_input_dimensions(WIDTH, HEIGHT).unwrap();
    encoder.set_input_frame_rate(280_896, 0x0100_0000).unwrap();
    encoder.open(&file.path).unwrap();
    for index in 0..FRAME_COUNT {
        encoder
            .write_frame(&rgb565_frame(index), RGB565_STRIDE)
            .unwrap();
    }
    encoder.close().unwrap();
    file
}

#[test]
fn ffv1_roundtrip_path_and_bytes() {
    let file = encode("ffv1", "ffv1", 0);

    let mut decoder = Decoder::open(&file.path).unwrap();
    let mut frames = 0;
    while decoder.read().unwrap() {
        assert_eq!(decoder.width(), WIDTH);
        assert_eq!(decoder.height(), HEIGHT);
        // FFV1 advertises bgr0, which the C priority table prefers over yuv420p.
        assert_eq!(decoder.pixel_format_name(), "bgr0");
        frames += 1;
    }
    assert_eq!(frames, FRAME_COUNT);
    drop(decoder);

    let mut decoder = Decoder::open(&file.path).unwrap();
    let mut frames = 0;
    let mut minimum_psnr = f64::INFINITY;
    while decoder.read().unwrap() {
        let expected = rgb565_frame(frames);
        let mut actual = vec![0_u8; RGB565_STRIDE * HEIGHT as usize];
        decoder
            .copy_frame(ColorFormat::Rgb565, &mut actual, RGB565_STRIDE)
            .unwrap();
        minimum_psnr = minimum_psnr.min(psnr_rgb565(&expected, &actual));
        frames += 1;
    }
    assert_eq!(frames, FRAME_COUNT);
    assert!(
        minimum_psnr >= 30.0,
        "FFV1 RGB565 round-trip PSNR {minimum_psnr:.2} dB"
    );

    let bytes = std::fs::read(&file.path).unwrap();
    let mut decoder = Decoder::open_bytes(bytes).unwrap();
    let mut frames = 0;
    while decoder.read().unwrap() {
        assert_eq!(decoder.width(), WIDTH);
        assert_eq!(decoder.height(), HEIGHT);
        frames += 1;
    }
    assert_eq!(frames, FRAME_COUNT, "in-memory decode frame count");
}

#[test]
fn h264_roundtrip() {
    let mut encoder = Encoder::new();
    let mut chosen = None;
    for codec in ["libx264", "libopenh264"] {
        if encoder.set_video(Some(codec), 4_000_000, 0).is_ok() {
            chosen = Some(codec);
            break;
        }
    }
    let codec = chosen.expect(
        "this FFmpeg build has neither libx264 nor libopenh264; \
         install an H.264 encoder to run this test",
    );
    encoder.set_audio(None, 0).unwrap();
    // MP4 exercises the H.264 quicktime YUV 4:2:0 branch and the MP4 demuxer.
    encoder.set_container(Some("mp4")).unwrap();
    encoder.set_input_format(ColorFormat::Rgb565).unwrap();
    encoder.set_dimensions(WIDTH, HEIGHT);
    encoder.set_input_dimensions(WIDTH, HEIGHT).unwrap();
    let format = encoder.video_pixel_format().unwrap();
    assert!(
        format == feature_ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_YUV420P
            || format == feature_ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_YUV444P
    );
    let file = TempFile::new("h264");
    encoder.open(&file.path).unwrap();
    for index in 0..FRAME_COUNT {
        encoder
            .write_frame(&rgb565_frame(index), RGB565_STRIDE)
            .unwrap();
    }
    encoder.close().unwrap();

    let mut decoder = Decoder::open(&file.path).unwrap();
    let mut frames = 0;
    let mut minimum_psnr = f64::INFINITY;
    while decoder.read().unwrap() {
        assert_eq!(decoder.width(), WIDTH);
        assert_eq!(decoder.height(), HEIGHT);
        assert_eq!(decoder.pixel_format_name(), "yuv420p");
        let expected = rgb565_frame(frames);
        let mut actual = vec![0_u8; RGB565_STRIDE * HEIGHT as usize];
        decoder
            .copy_frame(ColorFormat::Rgb565, &mut actual, RGB565_STRIDE)
            .unwrap();
        minimum_psnr = minimum_psnr.min(psnr_rgb565(&expected, &actual));
        frames += 1;
    }
    assert_eq!(frames, FRAME_COUNT, "{codec}: decoded frame count");
    assert!(
        minimum_psnr >= 22.0,
        "{codec}: PSNR {minimum_psnr:.2} dB below 22 dB"
    );

    let bytes = std::fs::read(&file.path).unwrap();
    let mut decoder = Decoder::open_bytes(bytes).unwrap();
    let mut frames = 0;
    while decoder.read().unwrap() {
        assert_eq!(decoder.width(), WIDTH);
        assert_eq!(decoder.height(), HEIGHT);
        frames += 1;
    }
    assert_eq!(frames, FRAME_COUNT, "{codec}: in-memory decode frame count");
}

#[test]
fn scale_quadrant_pattern_and_reuse() {
    // 2x2 RGB24: red, green / blue, white.
    let input = [
        255, 0, 0, 0, 255, 0, // red, green
        0, 0, 255, 255, 255, 255, // blue, white
    ];
    let expected = [
        [255, 0, 0],
        [255, 0, 0],
        [0, 255, 0],
        [0, 255, 0],
        [255, 0, 0],
        [255, 0, 0],
        [0, 255, 0],
        [0, 255, 0],
        [0, 0, 255],
        [0, 0, 255],
        [255, 255, 255],
        [255, 255, 255],
        [0, 0, 255],
        [0, 0, 255],
        [255, 255, 255],
        [255, 255, 255],
    ];
    let mut output = vec![0_u8; 4 * 4 * 3];
    scale(&input, 2, 2, 6, &mut output, 4, 4, 12, ColorFormat::Rgb8, 0).unwrap();
    check_quadrants(&output, &expected);

    // Reuse one context for a second, different source pattern.
    let mut scaler = Scaler::new(ColorFormat::Rgb8, 2, 2, 4, 4, 0).unwrap();
    let second = [
        0, 0, 0, 255, 0, 255, // black, magenta
        255, 255, 0, 0, 255, 255, // yellow, cyan
    ];
    let expected = [
        [0, 0, 0],
        [0, 0, 0],
        [255, 0, 255],
        [255, 0, 255],
        [0, 0, 0],
        [0, 0, 0],
        [255, 0, 255],
        [255, 0, 255],
        [255, 255, 0],
        [255, 255, 0],
        [0, 255, 255],
        [0, 255, 255],
        [255, 255, 0],
        [255, 255, 0],
        [0, 255, 255],
        [0, 255, 255],
    ];
    output.fill(0);
    scaler.run(&second, 6, &mut output, 12).unwrap();
    check_quadrants(&output, &expected);

    // A stride shorter than one packed row is rejected instead of reading past it.
    assert!(scaler.run(&second, 4, &mut output, 12).is_err());
}

#[test]
fn scale_wide_gradient_size() {
    // 2x1 -> 4x2: nearest-neighbour doubles every sample, so the output width/height and
    // each 2x2 block must match the source colour.
    let input = [10, 20, 30, 40, 50, 60];
    let mut output = vec![0_u8; 4 * 2 * 3];
    scale(&input, 2, 1, 6, &mut output, 4, 2, 12, ColorFormat::Rgb8, 0).unwrap();
    let expected = [
        [10, 20, 30],
        [10, 20, 30],
        [40, 50, 60],
        [40, 50, 60],
        [10, 20, 30],
        [10, 20, 30],
        [40, 50, 60],
        [40, 50, 60],
    ];
    check_quadrants(&output, &expected);
}

#[test]
fn errors_preserve_c_semantics() {
    let mut encoder = Encoder::new();
    encoder.set_audio(None, 0).unwrap();
    encoder.set_video(None, 0, 0).unwrap();
    assert!(matches!(
        encoder.open("feature-ffmpeg-does-not-exist.mkv"),
        Err(Error::NoVideoCodec)
    ));
    assert!(matches!(
        encoder.write_frame(&[0, 0], 2),
        Err(Error::NotOpen)
    ));
    assert!(matches!(
        encoder.set_video(Some("not-a-codec"), 0, 0),
        Err(Error::CodecNotFound(_))
    ));
    assert!(matches!(
        encoder.set_container(Some("not-a-container")),
        Err(Error::ContainerNotFound(_))
    ));
    assert!(!encoder.verify_container());

    encoder.set_container(Some("matroska")).unwrap();
    // FFV1 has no `crf` option, so a negative bitrate is rejected in set_video,
    // exactly where FFmpegEncoderSetVideo checks av_opt_find().
    assert!(matches!(
        encoder.set_video(Some("ffv1"), -1, 0),
        Err(Error::UnsupportedOption { option: "crf", .. })
    ));
}

#[test]
fn scale_quality_levels_clamp() {
    assert_eq!(quality_flags(-100), quality_flags(0));
    assert_eq!(quality_flags(100), quality_flags(5));
    assert_eq!(
        quality_flags(2),
        feature_ffmpeg::ffi::SwsFlags::SWS_BILINEAR as i32
    );
}

fn check_quadrants(actual: &[u8], expected: &[[u8; 3]]) {
    assert_eq!(actual.len(), expected.len() * 3);
    for (index, expected) in expected.iter().enumerate() {
        assert_eq!(
            &actual[index * 3..index * 3 + 3],
            expected,
            "pixel {index} mismatch"
        );
    }
}
