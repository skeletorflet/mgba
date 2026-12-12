//! Audio tests for the encoder, decoder and resampler ports.
//!
//! Run from the crate directory with the SDK DLLs on the Windows-format PATH:
//!
//! ```text
//! PATH="C:\...\rust\vendor\ffmpeg\bin;$PATH" cargo test
//! ```

use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use feature_ffmpeg::ffi::AVSampleFormat;
use feature_ffmpeg::{AudioFormat, Decoder, Encoder, Error, Resampler, resample};

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const AMPLITUDE: i16 = 16_384;
const FREQUENCY: f32 = 1_000.0;

struct TempFile {
    path: PathBuf,
}

impl TempFile {
    fn new(tag: &str, extension: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "feature-ffmpeg-audio-{}-{tag}-{counter}.{extension}",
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

/// One second of an interleaved stereo sine at 48 kHz, both channels identical.
fn sine_i16() -> Vec<i16> {
    let frames = SAMPLE_RATE as usize;
    let mut buffer = Vec::with_capacity(frames * CHANNELS as usize);
    for index in 0..frames {
        let phase = TAU * FREQUENCY * index as f32 / SAMPLE_RATE as f32;
        let sample = (phase.sin() * f32::from(AMPLITUDE)) as i16;
        buffer.push(sample);
        buffer.push(sample);
    }
    buffer
}

fn rms_i16(samples: &[i16]) -> f64 {
    let sum = samples
        .iter()
        .map(|&sample| f64::from(sample) * f64::from(sample))
        .sum::<f64>();
    (sum / samples.len() as f64).sqrt()
}

fn rms_f32(samples: &[f32]) -> f64 {
    let sum = samples
        .iter()
        .map(|&sample| f64::from(sample) * f64::from(sample))
        .sum::<f64>();
    (sum / samples.len() as f64).sqrt()
}

/// Encodes `samples` with an audio-only encoder.
///
/// The input rate is set before the codec so `FFmpegEncoderSetAudio` negotiates from it,
/// which is the order a caller uses when the rate is known up front.
fn encode_audio(codec: &str, container: &str, samples: &[i16]) -> Option<TempFile> {
    let mut encoder = Encoder::new();
    encoder
        .set_video(None, 0, 0)
        .expect("disabling video cannot fail");
    encoder.set_audio(Some(codec), 0).ok()?;
    encoder.set_container(Some(container)).unwrap();
    encoder.set_input_sample_rate(SAMPLE_RATE).unwrap();
    // Re-negotiate now that the input rate is known.
    encoder.set_audio(Some(codec), 0).unwrap();
    let extension = match container {
        "flac" => "flac",
        "mp4" => "m4a",
        other => other,
    };
    let file = TempFile::new(codec, extension);
    encoder.open(&file.path).unwrap();
    encoder.write_audio(samples).unwrap();
    encoder.close().unwrap();
    Some(file)
}

fn decode_audio(file: &TempFile) -> (Vec<f32>, u32, u32, AVSampleFormat) {
    let mut decoder = Decoder::open(&file.path).unwrap();
    assert!(decoder.has_audio(), "decoded file must expose an audio stream");
    let rate = decoder.audio_sample_rate();
    let channels = decoder.audio_channels();
    let format = decoder.audio_sample_format();
    let mut samples = Vec::new();
    let mut scratch = Vec::new();
    while decoder.read_audio().unwrap() {
        assert_eq!(decoder.audio_sample_rate(), rate);
        assert_eq!(decoder.audio_channels(), channels);
        let count = decoder.audio_samples();
        scratch.resize(count * channels as usize, 0.0);
        let written = decoder.copy_audio(&mut scratch).unwrap();
        samples.extend_from_slice(&scratch[..written * channels as usize]);
    }
    (samples, rate, channels, format)
}

#[test]
fn flac_sine_roundtrip() {
    let Some(file) = encode_audio("flac", "flac", &sine_i16()) else {
        panic!("this FFmpeg build has no FLAC encoder");
    };
    let (decoded, rate, channels, format) = decode_audio(&file);
    assert_eq!(rate, SAMPLE_RATE, "FLAC keeps the negotiated sample rate");
    assert_eq!(channels, CHANNELS);
    assert_eq!(
        format,
        AVSampleFormat::AV_SAMPLE_FMT_S16,
        "FLAC decodes to packed 16-bit"
    );

    let expected = sine_i16();
    let frames = decoded.len() / CHANNELS as usize;
    assert!(
        (SAMPLE_RATE as usize..SAMPLE_RATE as usize + 4608).contains(&frames),
        "FLAC decoded {frames} frames, expected {SAMPLE_RATE} plus at most one padded frame"
    );
    let decoded = &decoded[..expected.len()];
    let expected_rms = rms_i16(&expected) / 32_768.0;
    let actual_rms = rms_f32(decoded);
    assert!(
        (actual_rms - expected_rms).abs() / expected_rms < 1e-3,
        "FLAC RMS {actual_rms:.6} vs {expected_rms:.6}"
    );

    // s16 -> f32 is exact: every sample must survive the round trip. FFmpeg scales by
    // 1/32768, not 1/i16::MAX.
    for (index, (actual, expected)) in decoded.iter().zip(&expected).enumerate() {
        let expected = f64::from(*expected) / 32_768.0;
        assert!(
            (f64::from(*actual) - expected).abs() < 1e-6,
            "sample {index}: {actual} vs {expected}"
        );
    }
}

#[test]
fn aac_sine_roundtrip() {
    let Some(file) = encode_audio("aac", "mp4", &sine_i16()) else {
        panic!("this FFmpeg build has no AAC encoder");
    };
    let (decoded, rate, channels, format) = decode_audio(&file);
    assert_eq!(rate, SAMPLE_RATE, "AAC is forced to 48 kHz");
    assert_eq!(channels, CHANNELS);
    assert!(
        format == AVSampleFormat::AV_SAMPLE_FMT_FLTP
            || format == AVSampleFormat::AV_SAMPLE_FMT_FLT,
        "native AAC decoder emits float samples, got {}",
        format as i32
    );

    let expected = sine_i16();
    let expected_rms = rms_i16(&expected) / 32_768.0;
    let actual_rms = rms_f32(&decoded);
    assert!(
        (actual_rms - expected_rms).abs() / expected_rms < 0.05,
        "AAC RMS {actual_rms:.6} vs {expected_rms:.6}"
    );

    // AAC pads to whole frames (1024 samples) and may trim priming via edit lists, so
    // the count is close rather than exact.
    let frames = (decoded.len() / CHANNELS as usize) as i64;
    assert!(
        (frames - i64::from(SAMPLE_RATE)).abs() <= 4096,
        "AAC decoded {frames} frames, expected about {SAMPLE_RATE}"
    );
}

#[test]
fn audio_codecs_negotiate_expected_formats() {
    let mut encoder = Encoder::new();
    encoder.set_input_sample_rate(SAMPLE_RATE).unwrap();

    encoder.set_audio(Some("flac"), 0).unwrap();
    assert_eq!(encoder.audio_sample_rate(), Some(SAMPLE_RATE));
    assert_eq!(
        encoder.audio_sample_format(),
        Some(AVSampleFormat::AV_SAMPLE_FMT_S16)
    );

    encoder.set_audio(Some("aac"), 0).unwrap();
    assert_eq!(encoder.audio_sample_rate(), Some(48_000));
    assert_eq!(
        encoder.audio_sample_format(),
        Some(AVSampleFormat::AV_SAMPLE_FMT_FLTP)
    );

    // Vorbis and Opus cap at 48 kHz. Their sample format depends on the build:
    // libvorbis/libopus take packed samples while the native encoders use planar float.
    for codec in ["vorbis", "libvorbis", "opus", "libopus"] {
        if encoder.set_audio(Some(codec), 0).is_ok() {
            let rate = encoder.audio_sample_rate().unwrap();
            assert!(
                rate == SAMPLE_RATE,
                "{codec}: negotiated {rate} Hz, expected {SAMPLE_RATE}"
            );
            assert!(
                matches!(
                    encoder.audio_sample_format().unwrap(),
                    AVSampleFormat::AV_SAMPLE_FMT_S16
                        | AVSampleFormat::AV_SAMPLE_FMT_FLT
                        | AVSampleFormat::AV_SAMPLE_FMT_FLTP
                ),
                "{codec}: unexpected sample format"
            );
        }
    }

    // Unknown codecs are rejected where avcodec_find_encoder_by_name returns null.
    assert!(matches!(
        encoder.set_audio(Some("not-a-codec"), 0),
        Err(Error::CodecNotFound(_))
    ));

    // Clearing the audio codec is always allowed, even with no encoder configured.
    encoder.set_audio(None, 0).unwrap();
    assert_eq!(encoder.audio_sample_rate(), None);
}

#[test]
fn audio_only_and_video_only_decoders() {
    // Audio-only file: the video side reports end immediately.
    let file = encode_audio("flac", "flac", &sine_i16()).expect("FLAC encoder");
    let mut decoder = Decoder::open(&file.path).unwrap();
    assert!(decoder.has_audio());
    assert!(!decoder.read().unwrap(), "an audio-only file has no video");
    assert_eq!(decoder.frames_decoded(), 0);

    // Video-only file: the audio side reports end immediately.
    let video = {
        let mut encoder = Encoder::new();
        encoder.set_audio(None, 0).unwrap();
        encoder.set_video(Some("ffv1"), 0, 0).unwrap();
        let file = TempFile::new("video-only", "mkv");
        encoder.open(&file.path).unwrap();
        encoder.set_input_format(feature_ffmpeg::ColorFormat::Rgb565).unwrap();
        let frame = vec![0_u8; 240 * 160 * 2];
        encoder.write_frame(&frame, 240 * 2).unwrap();
        encoder.close().unwrap();
        file
    };
    let mut decoder = Decoder::open(&video.path).unwrap();
    assert!(!decoder.has_audio());
    assert_eq!(decoder.audio_sample_rate(), 0);
    assert_eq!(decoder.audio_channels(), 0);
    assert!(!decoder.read_audio().unwrap());
    assert!(!decoder.read_audio().unwrap());
}

#[test]
fn resampler_48k_to_44k1_stereo() {
    let input = sine_i16();
    let input_format = AudioFormat::new(SAMPLE_RATE, CHANNELS, AVSampleFormat::AV_SAMPLE_FMT_S16);
    let output_format =
        AudioFormat::new(44_100, CHANNELS, AVSampleFormat::AV_SAMPLE_FMT_S16);
    let mut resampler = Resampler::new(input_format, output_format).unwrap();
    let capacity = resampler.out_samples(SAMPLE_RATE as usize).unwrap() + 64;
    let mut output = vec![0_u8; capacity * CHANNELS as usize * 2];
    let input_samples = SAMPLE_RATE as usize;
    let input_bytes = unsafe {
        std::slice::from_raw_parts(input.as_ptr().cast::<u8>(), input.len() * 2)
    };
    let written = resampler
        .convert_packed(input_bytes, input_samples, &mut output, capacity)
        .unwrap();
    assert!(
        (43_000..=45_000).contains(&written),
        "resampled {written} samples per channel"
    );

    let output = &output[..written * CHANNELS as usize * 2];
    let samples: Vec<i16> = output
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect();
    let expected_rms = rms_i16(&input) / f64::from(i16::MAX);
    let actual_rms = rms_f32(
        &samples
            .iter()
            .map(|&sample| f32::from(sample) / f32::from(i16::MAX))
            .collect::<Vec<_>>(),
    );
    assert!(
        (actual_rms - expected_rms).abs() / expected_rms < 0.01,
        "48k->44.1k RMS {actual_rms:.6} vs {expected_rms:.6}"
    );
}

#[test]
fn resampler_44k1_to_48k_mono() {
    // Mono 44.1 kHz input: 1 second at 1 kHz.
    let frames = 44_100;
    let mut input = Vec::with_capacity(frames);
    for index in 0..frames {
        let phase = TAU * FREQUENCY * index as f32 / 44_100.0;
        input.push((phase.sin() * f32::from(AMPLITUDE)) as i16);
    }
    let input_format = AudioFormat::new(44_100, 1, AVSampleFormat::AV_SAMPLE_FMT_S16);
    let output_format = AudioFormat::new(SAMPLE_RATE, 1, AVSampleFormat::AV_SAMPLE_FMT_S16);

    // One-shot helper, mirroring the C function's create/convert/free pattern.
    let input_bytes = unsafe {
        std::slice::from_raw_parts(input.as_ptr().cast::<u8>(), input.len() * 2)
    };
    let mut output = vec![0_u8; (SAMPLE_RATE as usize + 1024) * 2];
    let written = resample(input_bytes, input_format, &mut output, output_format).unwrap();
    assert!(
        (47_000..=49_500).contains(&written),
        "resampled {written} mono samples"
    );

    let samples: Vec<i16> = output[..written * 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect();
    let expected_rms = rms_i16(&input) / f64::from(i16::MAX);
    let actual_rms = rms_f32(
        &samples
            .iter()
            .map(|&sample| f32::from(sample) / f32::from(i16::MAX))
            .collect::<Vec<_>>(),
    );
    assert!(
        (actual_rms - expected_rms).abs() / expected_rms < 0.01,
        "44.1k->48k mono RMS {actual_rms:.6} vs {expected_rms:.6}"
    );
}

#[test]
fn resampler_errors() {
    // Zero rate/channel count is rejected before any FFmpeg call.
    assert!(matches!(
        Resampler::new(
            AudioFormat::new(0, 2, AVSampleFormat::AV_SAMPLE_FMT_S16),
            AudioFormat::new(48_000, 2, AVSampleFormat::AV_SAMPLE_FMT_S16),
        ),
        Err(Error::InvalidAudioFormat { .. })
    ));
    assert!(matches!(
        Resampler::new(
            AudioFormat::new(48_000, 0, AVSampleFormat::AV_SAMPLE_FMT_S16),
            AudioFormat::new(48_000, 2, AVSampleFormat::AV_SAMPLE_FMT_S16),
        ),
        Err(Error::InvalidAudioFormat { .. })
    ));

    let mut resampler = Resampler::new(
        AudioFormat::new(SAMPLE_RATE, CHANNELS, AVSampleFormat::AV_SAMPLE_FMT_S16),
        AudioFormat::new(SAMPLE_RATE, CHANNELS, AVSampleFormat::AV_SAMPLE_FMT_S16),
    )
    .unwrap();

    // Too little input or output space is reported rather than read/written past.
    let input = [0_u8; 4];
    let mut output = [0_u8; 4];
    assert!(matches!(
        resampler.convert_packed(&input, 2, &mut output, 1),
        Err(Error::BufferTooSmall { .. })
    ));
    assert!(matches!(
        resampler.convert_packed(&input, 1, &mut output, 64),
        Err(Error::BufferTooSmall { .. })
    ));

    // convert_packed only handles packed formats.
    let mut planar = Resampler::new(
        AudioFormat::new(SAMPLE_RATE, CHANNELS, AVSampleFormat::AV_SAMPLE_FMT_FLTP),
        AudioFormat::new(SAMPLE_RATE, CHANNELS, AVSampleFormat::AV_SAMPLE_FMT_S16),
    )
    .unwrap();
    assert!(matches!(
        planar.convert_packed(&input, 1, &mut output, 64),
        Err(Error::UnsupportedSampleFormat(_))
    ));
}

#[test]
fn encoder_audio_error_paths() {
    let mut encoder = Encoder::new();
    encoder.set_input_sample_rate(SAMPLE_RATE).unwrap();

    // Writing before open is a no-op in C, not an error.
    assert!(!encoder.write_audio_frame(0, 0).unwrap());

    // Interleaved buffers must hold complete stereo pairs.
    assert!(matches!(
        encoder.write_audio(&[1, 2, 3]),
        Err(Error::InvalidAudioBuffer { length: 3 })
    ));

    // An open encoder with neither codec fails like FFmpegEncoderVerifyContainer.
    encoder.set_audio(None, 0).unwrap();
    encoder.set_video(None, 0, 0).unwrap();
    assert!(matches!(
        encoder.open(std::env::temp_dir().join("feature-ffmpeg-audio-none.flac")),
        Err(Error::NoCodec)
    ));

    // Audio-only encoders still require a container that muxes the codec. ADTS only
    // accepts AAC, so FLAC is rejected exactly like avformat_query_codec does.
    encoder.set_audio(Some("flac"), 0).unwrap();
    encoder.set_container(Some("adts")).unwrap();
    assert!(!encoder.verify_container());
    assert!(encoder.open(std::env::temp_dir().join("feature-ffmpeg-audio.aac")).is_err());
}

#[test]
fn available_audio_codecs_roundtrip() {
    let expected = sine_i16();
    let expected_rms = rms_i16(&expected) / 32_768.0;
    let mut exercised = Vec::new();
    for (codec, container) in [
        ("flac", "flac"),
        ("aac", "mp4"),
        ("libvorbis", "ogg"),
        ("vorbis", "ogg"),
        ("libopus", "ogg"),
        ("opus", "ogg"),
    ] {
        let Some(file) = encode_audio(codec, container, &expected) else {
            continue;
        };
        let (decoded, rate, channels, _) = decode_audio(&file);
        assert_eq!(rate, SAMPLE_RATE, "{codec}");
        assert_eq!(channels, CHANNELS, "{codec}");
        // Ignore the silence of the padded final encoder frame.
        let decoded = &decoded[..decoded.len().min(expected.len())];
        let actual_rms = rms_f32(decoded);
        let tolerance = if codec == "flac" { 1e-3 } else { 0.05 };
        assert!(
            (actual_rms - expected_rms).abs() / expected_rms < tolerance,
            "{codec}: RMS {actual_rms:.6} vs {expected_rms:.6}"
        );
        exercised.push(codec);
    }
    assert!(
        exercised.contains(&"flac") && exercised.contains(&"aac"),
        "FLAC and AAC are required: {exercised:?}"
    );
}

#[test]
fn audio_and_video_interleave() {
    const VIDEO_FRAMES: u32 = 10;
    let samples = sine_i16();
    let per_frame = samples.len() / VIDEO_FRAMES as usize;

    let mut encoder = Encoder::new();
    encoder.set_input_sample_rate(SAMPLE_RATE).unwrap();
    encoder.set_audio(Some("flac"), 0).unwrap();
    encoder.set_video(Some("ffv1"), 0, 0).unwrap();
    encoder.set_container(Some("matroska")).unwrap();
    encoder.set_input_format(feature_ffmpeg::ColorFormat::Rgb565).unwrap();
    encoder.set_dimensions(240, 160);
    encoder.set_input_dimensions(240, 160).unwrap();

    let file = TempFile::new("interleaved", "mkv");
    encoder.open(&file.path).unwrap();
    let frame = vec![0_u8; 240 * 160 * 2];
    for index in 0..VIDEO_FRAMES as usize {
        encoder.write_frame(&frame, 240 * 2).unwrap();
        encoder
            .write_audio(&samples[index * per_frame..(index + 1) * per_frame])
            .unwrap();
    }
    encoder.close().unwrap();

    let mut decoder = Decoder::open(&file.path).unwrap();
    assert!(decoder.has_audio());
    let mut video_frames = 0;
    let mut audio_samples = 0;
    let mut video_done = false;
    let mut audio_done = false;
    while !video_done || !audio_done {
        if !video_done && decoder.read().unwrap() {
            video_frames += 1;
        } else {
            video_done = true;
        }
        if !audio_done && decoder.read_audio().unwrap() {
            let mut scratch = vec![0.0_f32; decoder.audio_samples() * CHANNELS as usize];
            let written = decoder.copy_audio(&mut scratch).unwrap();
            audio_samples += written;
        } else {
            audio_done = true;
        }
    }
    assert_eq!(video_frames, VIDEO_FRAMES, "video frame count");
    assert!(
        (SAMPLE_RATE as usize..=SAMPLE_RATE as usize + 4608).contains(&audio_samples),
        "audio sample count {audio_samples}, expected {SAMPLE_RATE} plus padding"
    );
}

#[test]
fn input_sample_rate_change_while_open() {
    // Port of the audioRateChanged path: the encoder rate is fixed at 48 kHz, the
    // resampler is rebuilt when the input rate changes from 48 kHz to 24 kHz.
    let sine = sine_i16();
    let first = &sine[..SAMPLE_RATE as usize]; // half a second at 48 kHz
    let mut second = Vec::new(); // half a second at 24 kHz
    for index in 0..(24_000 / 2) as usize {
        let phase = TAU * FREQUENCY * index as f32 / 24_000.0;
        let sample = (phase.sin() * f32::from(AMPLITUDE)) as i16;
        second.push(sample);
        second.push(sample);
    }

    let mut encoder = Encoder::new();
    encoder.set_input_sample_rate(SAMPLE_RATE).unwrap();
    encoder.set_audio(Some("flac"), 0).unwrap();
    encoder.set_video(None, 0, 0).unwrap();
    encoder.set_container(Some("flac")).unwrap();
    let file = TempFile::new("rate-change", "flac");
    encoder.open(&file.path).unwrap();
    encoder.write_audio(first).unwrap();
    encoder.set_input_sample_rate(24_000).unwrap();
    encoder.write_audio(&second).unwrap();
    encoder.close().unwrap();

    let (decoded, rate, channels, _) = decode_audio(&file);
    assert_eq!(rate, SAMPLE_RATE);
    assert_eq!(channels, CHANNELS);
    let frames = (decoded.len() / CHANNELS as usize) as i64;
    // Every captured sample is kept; the boundary padding adds at most a frame per
    // flush (the old and the new rate).
    assert!(
        frames >= i64::from(SAMPLE_RATE) && frames <= i64::from(SAMPLE_RATE) + 2 * 4608,
        "rate change produced {frames} frames, expected between {SAMPLE_RATE} and {}",
        SAMPLE_RATE + 2 * 4608
    );
}

#[test]
fn resampler_channel_conversion() {
    // Mono 48 kHz -> stereo 48 kHz: both output channels carry the same samples.
    let mono: Vec<i16> = (0..SAMPLE_RATE)
        .map(|index| {
            let phase = TAU * FREQUENCY * index as f32 / SAMPLE_RATE as f32;
            (phase.sin() * f32::from(AMPLITUDE)) as i16
        })
        .collect();
    let mono_bytes =
        unsafe { std::slice::from_raw_parts(mono.as_ptr().cast::<u8>(), mono.len() * 2) };
    let mut stereo_out = vec![0_u8; SAMPLE_RATE as usize * 4];
    let mut resampler = Resampler::new(
        AudioFormat::new(SAMPLE_RATE, 1, AVSampleFormat::AV_SAMPLE_FMT_S16),
        AudioFormat::new(SAMPLE_RATE, CHANNELS, AVSampleFormat::AV_SAMPLE_FMT_S16),
    )
    .unwrap();
    let written = resampler
        .convert_packed(mono_bytes, SAMPLE_RATE as usize, &mut stereo_out, SAMPLE_RATE as usize)
        .unwrap();
    assert_eq!(written, SAMPLE_RATE as usize);
    for (index, pair) in stereo_out.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(
            pair[..2],
            pair[2..],
            "stereo frame {index} has different channels"
        );
    }

    // Stereo 48 kHz -> mono 48 kHz: the (identical) channels collapse to one.
    let stereo = sine_i16();
    let stereo_bytes =
        unsafe { std::slice::from_raw_parts(stereo.as_ptr().cast::<u8>(), stereo.len() * 2) };
    let mut mono_out = vec![0_u8; SAMPLE_RATE as usize * 2];
    let mut resampler = Resampler::new(
        AudioFormat::new(SAMPLE_RATE, CHANNELS, AVSampleFormat::AV_SAMPLE_FMT_S16),
        AudioFormat::new(SAMPLE_RATE, 1, AVSampleFormat::AV_SAMPLE_FMT_S16),
    )
    .unwrap();
    let written = resampler
        .convert_packed(stereo_bytes, SAMPLE_RATE as usize, &mut mono_out, SAMPLE_RATE as usize)
        .unwrap();
    assert_eq!(written, SAMPLE_RATE as usize);
    let samples: Vec<i16> = mono_out
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect();
    let actual_rms = rms_f32(
        &samples
            .iter()
            .map(|&sample| f32::from(sample) / f32::from(i16::MAX))
            .collect::<Vec<_>>(),
    );
    let expected_rms = rms_i16(&mono) / f64::from(i16::MAX);
    assert!(
        (actual_rms - expected_rms).abs() / expected_rms < 1e-3,
        "stereo->mono RMS {actual_rms:.6} vs {expected_rms:.6}"
    );
}
