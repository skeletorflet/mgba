//! Differential tests against the compiled C originals.

use std::ffi::c_void;

use util_extra::text_codec::unicode;
use util_extra::{
    AudioBuffer, ConvolutionKernel, CosineInterpolator, Interpolator, InterpolatorType,
    MappedMemory, Rectangle, Resampler, SincInterpolator, TextCodec, convolve_1d_pad0_packed_s32,
    convolve_2d_clamp_channels8, convolve_2d_clamp_packed8,
};

unsafe extern "C" {
    fn oracle_resampler_new(
        kind: i32,
        channels: u32,
        source_capacity: usize,
        dest_capacity: usize,
    ) -> *mut c_void;
    fn oracle_resampler_free(handle: *mut c_void);
    fn oracle_resampler_set_rates(
        handle: *mut c_void,
        source_rate: f64,
        dest_rate: f64,
        consume: i32,
    );
    fn oracle_resampler_feed(handle: *mut c_void, samples: *const i16, frames: usize) -> usize;
    fn oracle_resampler_process(handle: *mut c_void) -> usize;
    fn oracle_resampler_source_available(handle: *mut c_void) -> usize;
    fn oracle_resampler_dest_available(handle: *mut c_void) -> usize;
    fn oracle_resampler_dump_source(handle: *mut c_void, out: *mut i16, frames: usize) -> usize;
    fn oracle_resampler_dump_dest(handle: *mut c_void, out: *mut i16, frames: usize) -> usize;
    fn oracle_resampler_timestamp(handle: *mut c_void) -> f64;

    fn oracle_interpolate(
        kind: i32,
        samples: *const i16,
        count: usize,
        time: f64,
        step: f64,
    ) -> i16;

    fn oracle_kernel_fill(rank: i32, dims: *const usize, mode: i32, normalize: i32, out: *mut f32);
    fn oracle_convolve_1d(
        src: *const i32,
        dst: *mut i32,
        length: usize,
        values: *const f32,
        klen: usize,
    );
    fn oracle_convolve_2d_packed(
        src: *const u8,
        dst: *mut u8,
        width: usize,
        height: usize,
        stride: usize,
        values: *const f32,
        kw: usize,
        kh: usize,
    );
    fn oracle_convolve_2d_channels(
        src: *const u8,
        dst: *mut u8,
        width: usize,
        height: usize,
        stride: usize,
        channels: usize,
        values: *const f32,
        kw: usize,
        kh: usize,
    );

    fn oracle_rect_union(rect: *mut i32, add: *const i32);
    fn oracle_rect_intersection(rect: *mut i32, add: *const i32) -> i32;
    fn oracle_rect_center(reference: *const i32, rect: *mut i32);

    fn oracle_anonymous_memory_map(size: usize) -> *mut u8;
    fn oracle_mapped_memory_free(memory: *mut u8, size: usize);

    fn oracle_codec_load(data: *const u8, size: usize, reverse: i32) -> *mut c_void;
    fn oracle_codec_free(handle: *mut c_void);
    fn oracle_codec_start(handle: *mut c_void, encode: i32);
    fn oracle_codec_advance(handle: *mut c_void, byte: u8, out: *mut u8, out_len: usize) -> isize;
    fn oracle_codec_finish(handle: *mut c_void, out: *mut u8, out_len: usize) -> isize;

    fn oracle_gbk_to_utf8(input: *const u8, length: usize, out: *mut u8, capacity: usize) -> usize;
    fn oracle_utf8_char(input: *const u8, length: usize, consumed: *mut usize) -> u32;
    fn oracle_utf16_char(input: *const u16, units: usize, consumed_bytes: *mut usize) -> u32;
    fn oracle_to_utf8(unichar: u32, out: *mut u8) -> usize;
    fn oracle_to_utf16(unichar: u32, out: *mut u16) -> usize;
}

/// xorshift32.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, bound: usize) -> usize {
        let bound = u32::try_from(bound).expect("bound fits u32");
        if bound == 0 {
            0
        } else {
            self.next_u32() as usize % bound as usize
        }
    }

    fn byte(&mut self) -> u8 {
        self.next_u32() as u8
    }

    fn i16(&mut self) -> i16 {
        self.next_u32() as u16 as i16
    }

    fn f32(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * (self.next_u32() as f32 / u32::MAX as f32)
    }
}

fn kernel_fill(kind: i32, dims: &[usize], normalize: bool) -> Vec<f32> {
    let mut out = vec![0.0f32; dims.iter().product()];
    // SAFETY: the oracle only reads `dims.len()` entries and writes the product.
    unsafe {
        oracle_kernel_fill(
            2,
            dims.as_ptr(),
            kind,
            i32::from(normalize),
            out.as_mut_ptr(),
        );
    }
    out
}

fn filled_kernel(mode: bool, dims: &[usize], normalize: bool) -> ConvolutionKernel {
    let mut kernel = ConvolutionKernel::new(dims);
    if mode {
        kernel.fill_circle(normalize);
    } else {
        kernel.fill_radial(normalize);
    }
    kernel
}

#[test]
fn convolution_fill_matches_c() {
    let mut rng = Rng::new(0x1234_5678);
    for _ in 0..200 {
        let width = 2 + rng.range(8);
        let height = 2 + rng.range(8);
        let dims = [width, height];
        for normalize in [false, true] {
            for mode in [false, true] {
                let c = kernel_fill(i32::from(mode), &dims, normalize);
                let rust = filled_kernel(mode, &dims, normalize);
                assert_eq!(rust.kernel().len(), c.len());
                for (index, (left, right)) in rust.kernel().iter().zip(&c).enumerate() {
                    assert_eq!(
                        left.to_bits(),
                        right.to_bits(),
                        "kernel {dims:?} normalize={normalize} mode={mode} index {index}"
                    );
                }
            }
        }
    }
}

#[test]
fn convolution_1d_matches_c() {
    let mut rng = Rng::new(0x2345_6789);
    for _ in 0..300 {
        let length = 1 + rng.range(40);
        let klen = 1 + rng.range(9);
        let src: Vec<i32> = (0..length).map(|_| rng.next_u32() as i32).collect();
        let values: Vec<f32> = (0..klen).map(|_| rng.f32(-2.0, 2.0)).collect();
        let kernel = ConvolutionKernel::from_parts(&[klen], values.clone()).unwrap();
        let mut expected = vec![0i32; length];
        // SAFETY: buffers are `length`/`klen` long.
        unsafe {
            oracle_convolve_1d(
                src.as_ptr(),
                expected.as_mut_ptr(),
                length,
                values.as_ptr(),
                klen,
            );
        }
        let mut actual = vec![0i32; length];
        convolve_1d_pad0_packed_s32(&src, &mut actual, length, &kernel);
        assert_eq!(actual, expected, "length={length} klen={klen}");
    }
}

#[test]
fn convolution_2d_packed_matches_c() {
    let mut rng = Rng::new(0x3456_789A);
    for _ in 0..250 {
        let width = 1 + rng.range(10);
        let height = 1 + rng.range(10);
        let stride = width + rng.range(4);
        let kw = 1 + rng.range(7);
        let kh = 1 + rng.range(7);
        let pixels = stride * height;
        let src: Vec<u8> = (0..pixels).map(|_| rng.byte()).collect();

        let mut weights: Vec<f32> = (0..kw * kh).map(|_| rng.f32(0.0, 1.0)).collect();
        let total: f32 = weights.iter().sum::<f32>().max(f32::EPSILON);
        for weight in &mut weights {
            *weight /= total;
        }

        let kernel = ConvolutionKernel::from_parts(&[kw, kh], weights.clone()).unwrap();
        let mut expected = vec![0u8; pixels];
        // SAFETY: buffers are `stride * height` long.
        unsafe {
            oracle_convolve_2d_packed(
                src.as_ptr(),
                expected.as_mut_ptr(),
                width,
                height,
                stride,
                weights.as_ptr(),
                kw,
                kh,
            );
        }
        let mut actual = vec![0u8; pixels];
        convolve_2d_clamp_packed8(&src, &mut actual, width, height, stride, &kernel);
        assert_eq!(
            actual, expected,
            "width={width} height={height} stride={stride} kernel={kw}x{kh}"
        );
    }
}

#[test]
fn convolution_2d_channels_matches_c() {
    let mut rng = Rng::new(0x4567_89AB);
    for _ in 0..200 {
        let width = 1 + rng.range(8);
        let height = 1 + rng.range(8);
        let channels = 1 + rng.range(4);
        let stride = (width + rng.range(3)) * channels;
        let kw = 1 + rng.range(5);
        let kh = 1 + rng.range(5);
        let samples = stride * height;
        let src: Vec<u8> = (0..samples).map(|_| rng.byte()).collect();

        let mut weights: Vec<f32> = (0..kw * kh).map(|_| rng.f32(0.0, 1.0)).collect();
        let total: f32 = weights.iter().sum::<f32>().max(f32::EPSILON);
        for weight in &mut weights {
            *weight /= total;
        }

        let kernel = ConvolutionKernel::from_parts(&[kw, kh], weights.clone()).unwrap();
        let mut expected = vec![0u8; samples];
        // SAFETY: buffers are `stride * height` long.
        unsafe {
            oracle_convolve_2d_channels(
                src.as_ptr(),
                expected.as_mut_ptr(),
                width,
                height,
                stride,
                channels,
                weights.as_ptr(),
                kw,
                kh,
            );
        }
        let mut actual = vec![0u8; samples];
        convolve_2d_clamp_channels8(&src, &mut actual, width, height, stride, channels, &kernel);
        assert_eq!(
            actual, expected,
            "width={width} height={height} channels={channels} stride={stride} kernel={kw}x{kh}"
        );
    }
}

#[test]
fn interpolation_matches_c() {
    let mut rng = Rng::new(0x5678_9ABC);
    for _ in 0..400 {
        let count = 1 + rng.range(80);
        let samples: Vec<i16> = (0..count).map(|_| rng.i16()).collect();
        let time = rng.f32(0.0, count as f32 - 0.001) as f64;
        let step = rng.f32(0.5, 2.0) as f64;

        let sinc = SincInterpolator::new(0, 0);
        let cosine = CosineInterpolator::new(0);
        for (kind, rust) in [
            (0, Interpolator::Sinc(sinc.clone())),
            (1, Interpolator::Cosine(cosine.clone())),
        ] {
            let expected =
                unsafe { oracle_interpolate(kind, samples.as_ptr(), samples.len(), time, step) };
            let actual = rust.interpolate(&samples[..], time, step);
            assert_eq!(
                actual, expected,
                "kind={kind} count={count} time={time} step={step}"
            );
        }
    }
}

struct ResamplerCase {
    kind: InterpolatorType,
    channels: usize,
    source_capacity: usize,
    dest_capacity: usize,
    source_rate: f64,
    dest_rate: f64,
    consume: bool,
}

fn run_rust_resampler(
    case: &ResamplerCase,
    input: &[i16],
) -> (usize, usize, usize, Vec<i16>, Vec<i16>, f64) {
    let mut resampler = Resampler::new(case.kind);
    let mut source = AudioBuffer::new(case.source_capacity, case.channels);
    assert_eq!(source.write(input), input.len() / case.channels);
    resampler.set_source(source, case.source_rate, case.consume);
    resampler.set_destination(
        AudioBuffer::new(case.dest_capacity, case.channels),
        case.dest_rate,
    );

    let read = resampler.process();
    let source_available = resampler.source().unwrap().available();
    let dest_available = resampler.destination().unwrap().available();
    let mut source_out = vec![0i16; source_available * case.channels];
    resampler.source().unwrap().dump(&mut source_out, 0);
    let mut dest_out = vec![0i16; dest_available * case.channels];
    resampler.destination().unwrap().dump(&mut dest_out, 0);
    (
        read,
        source_available,
        dest_available,
        source_out,
        dest_out,
        resampler.timestamp(),
    )
}

#[test]
fn resampler_matches_c() {
    let mut rng = Rng::new(0x6789_ABCD);
    let rates = [
        (44100.0, 48000.0),
        (48000.0, 44100.0),
        (32768.0, 48000.0),
        (48000.0, 32768.0),
        (44100.0, 44100.0),
        (24000.0, 48000.0),
    ];
    for iteration in 0..120 {
        let kind = if iteration % 2 == 0 {
            InterpolatorType::Sinc
        } else {
            InterpolatorType::Cosine
        };
        let channels = 1 + rng.range(2);
        let source_capacity = 64 + rng.range(256);
        let dest_capacity = 1 + rng.range(128);
        let frames = rng.range(source_capacity + 1);
        let (source_rate, dest_rate) = rates[rng.range(rates.len())];
        let consume = rng.next_u32() & 1 != 0;
        let input: Vec<i16> = (0..frames * channels).map(|_| rng.i16()).collect();

        let handle = unsafe {
            oracle_resampler_new(
                i32::from(kind == InterpolatorType::Cosine),
                channels as u32,
                source_capacity,
                dest_capacity,
            )
        };
        assert!(!handle.is_null());
        let fed = unsafe { oracle_resampler_feed(handle, input.as_ptr(), frames) };
        assert_eq!(fed, frames);
        unsafe {
            oracle_resampler_set_rates(handle, source_rate, dest_rate, i32::from(consume));
        }
        let c_read = unsafe { oracle_resampler_process(handle) };
        let c_source_available = unsafe { oracle_resampler_source_available(handle) };
        let c_dest_available = unsafe { oracle_resampler_dest_available(handle) };
        let mut c_source = vec![0i16; c_source_available * channels];
        let mut c_dest = vec![0i16; c_dest_available * channels];
        unsafe {
            oracle_resampler_dump_source(handle, c_source.as_mut_ptr(), c_source_available);
            oracle_resampler_dump_dest(handle, c_dest.as_mut_ptr(), c_dest_available);
        }
        let c_timestamp = unsafe { oracle_resampler_timestamp(handle) };
        unsafe { oracle_resampler_free(handle) };

        let case = ResamplerCase {
            kind,
            channels,
            source_capacity,
            dest_capacity,
            source_rate,
            dest_rate,
            consume,
        };
        let (read, source_available, dest_available, source, dest, timestamp) =
            run_rust_resampler(&case, &input);

        let context = format!(
            "kind={kind:?} ch={channels} sc={source_capacity} dc={dest_capacity} frames={frames} \
             src_rate={source_rate} dst_rate={dest_rate} consume={consume}"
        );
        assert_eq!(read, c_read, "read: {context}");
        assert_eq!(source_available, c_source_available, "source: {context}");
        assert_eq!(dest_available, c_dest_available, "dest: {context}");
        assert_eq!(source, c_source, "source samples: {context}");
        assert_eq!(dest, c_dest, "dest samples: {context}");
        assert_eq!(
            timestamp.to_bits(),
            c_timestamp.to_bits(),
            "timestamp: {context}"
        );
    }
}

#[test]
fn resampler_processes_across_calls() {
    let mut rng = Rng::new(0x789A_BCDE);
    for iteration in 0..60 {
        let kind = if iteration % 2 == 0 {
            InterpolatorType::Sinc
        } else {
            InterpolatorType::Cosine
        };
        let channels = 1 + rng.range(2);
        let source_capacity = 256;
        let dest_capacity = 32;
        let source_rate = 44100.0;
        let dest_rate = 48000.0;
        let frames = 200;
        let input: Vec<i16> = (0..frames * channels).map(|_| rng.i16()).collect();

        let handle = unsafe {
            oracle_resampler_new(
                i32::from(kind == InterpolatorType::Cosine),
                channels as u32,
                source_capacity,
                dest_capacity,
            )
        };
        unsafe {
            assert_eq!(
                oracle_resampler_feed(handle, input.as_ptr(), frames),
                frames
            );
            oracle_resampler_set_rates(handle, source_rate, dest_rate, 1);
        }
        let mut c_total = 0;
        for _ in 0..4 {
            c_total += unsafe { oracle_resampler_process(handle) };
        }
        let c_source = unsafe { oracle_resampler_source_available(handle) };
        let c_dest = unsafe { oracle_resampler_dest_available(handle) };
        let c_timestamp = unsafe { oracle_resampler_timestamp(handle) };
        let mut c_samples = vec![0i16; c_dest * channels];
        unsafe {
            oracle_resampler_dump_dest(handle, c_samples.as_mut_ptr(), c_dest);
            oracle_resampler_free(handle);
        }

        let mut resampler = Resampler::new(kind);
        let mut source = AudioBuffer::new(source_capacity, channels);
        source.write(&input);
        resampler.set_source(source, source_rate, true);
        resampler.set_destination(AudioBuffer::new(dest_capacity, channels), dest_rate);
        let mut total = 0;
        for _ in 0..4 {
            total += resampler.process();
        }
        let dest = resampler.destination().unwrap();
        let mut samples = vec![0i16; dest.available() * channels];
        dest.dump(&mut samples, 0);

        assert_eq!(total, c_total, "iteration {iteration}");
        assert_eq!(
            resampler.source().unwrap().available(),
            c_source,
            "iteration {iteration}"
        );
        assert_eq!(dest.available(), c_dest, "iteration {iteration}");
        assert_eq!(samples, c_samples, "iteration {iteration}");
        assert_eq!(
            resampler.timestamp().to_bits(),
            c_timestamp.to_bits(),
            "iteration {iteration}"
        );
    }
}

#[test]
fn geometry_matches_c() {
    let mut rng = Rng::new(0x89AB_CDEF);
    for _ in 0..2000 {
        let rect = [
            rng.next_u32() as i32 % 200 - 100,
            rng.next_u32() as i32 % 200 - 100,
            rng.next_u32() as i32 % 150,
            rng.next_u32() as i32 % 150,
        ];
        let add = [
            rng.next_u32() as i32 % 200 - 100,
            rng.next_u32() as i32 % 200 - 100,
            rng.next_u32() as i32 % 150,
            rng.next_u32() as i32 % 150,
        ];

        let mut c_union = rect;
        unsafe { oracle_rect_union(c_union.as_mut_ptr(), add.as_ptr()) };
        let mut rust_union = Rectangle::new(rect[0], rect[1], rect[2], rect[3]);
        rust_union.union_with(&Rectangle::new(add[0], add[1], add[2], add[3]));
        assert_eq!(
            [
                rust_union.x,
                rust_union.y,
                rust_union.width,
                rust_union.height
            ],
            c_union,
            "union rect={rect:?} add={add:?}"
        );

        let mut c_intersection = rect;
        let c_hit = unsafe { oracle_rect_intersection(c_intersection.as_mut_ptr(), add.as_ptr()) };
        let mut rust_intersection = Rectangle::new(rect[0], rect[1], rect[2], rect[3]);
        let rust_hit =
            rust_intersection.intersection(&Rectangle::new(add[0], add[1], add[2], add[3]));
        assert_eq!(
            i32::from(rust_hit),
            c_hit,
            "intersection rect={rect:?} add={add:?}"
        );
        if rust_hit {
            assert_eq!(
                [
                    rust_intersection.x,
                    rust_intersection.y,
                    rust_intersection.width,
                    rust_intersection.height
                ],
                c_intersection,
                "intersection rect={rect:?} add={add:?}"
            );
        }

        let mut c_center = rect;
        unsafe { oracle_rect_center(add.as_ptr(), c_center.as_mut_ptr()) };
        let mut rust_center = Rectangle::new(rect[0], rect[1], rect[2], rect[3]);
        rust_center.center_in(&Rectangle::new(add[0], add[1], add[2], add[3]));
        assert_eq!(
            [
                rust_center.x,
                rust_center.y,
                rust_center.width,
                rust_center.height
            ],
            c_center,
            "center rect={rect:?} ref={add:?}"
        );
    }
}

#[test]
fn memory_map_is_zeroed_like_c() {
    let mut rng = Rng::new(0x9ABC_DEF0);
    for _ in 0..100 {
        let size = rng.range(256);
        let c = unsafe { oracle_anonymous_memory_map(size) };
        assert!(!c.is_null());
        let c_slice = unsafe { std::slice::from_raw_parts(c, size) };
        let rust = MappedMemory::anonymous(size);
        assert_eq!(rust.as_slice(), c_slice);
        unsafe { oracle_mapped_memory_free(c, size) };
    }
}

fn oracle_codec(bytes: &[u8], reverse: bool) -> Option<*mut c_void> {
    let handle = unsafe { oracle_codec_load(bytes.as_ptr(), bytes.len(), i32::from(reverse)) };
    if handle.is_null() || handle as usize == 1 {
        None
    } else {
        Some(handle)
    }
}

fn codec_output(handle: *mut c_void, encode: bool, input: &[u8]) -> Vec<u8> {
    unsafe { oracle_codec_start(handle, i32::from(encode)) };
    let mut output = Vec::new();
    let mut buffer = [0u8; 8];
    for &byte in input {
        let length = unsafe { oracle_codec_advance(handle, byte, buffer.as_mut_ptr(), 8) };
        if length > 0 {
            output.extend_from_slice(&buffer[..length as usize]);
        }
    }
    let length = unsafe { oracle_codec_finish(handle, buffer.as_mut_ptr(), 8) };
    if length > 0 {
        output.extend_from_slice(&buffer[..length as usize]);
    }
    output
}

fn codec_matches(tbl: &[u8], decode_input: &[u8], reverse: bool) {
    let handle = oracle_codec(tbl, reverse);
    let rust = TextCodec::from_tbl_bytes(tbl, reverse);
    match (handle, rust) {
        (None, Err(_)) => {}
        (Some(_), Err(error)) => panic!("C accepted TBL, Rust rejected: {error:?}\n{tbl:?}"),
        (None, Ok(_)) => panic!("C rejected TBL, Rust accepted\n{tbl:?}"),
        (Some(handle), Ok(codec)) => {
            let expected = codec_output(handle, false, decode_input);
            unsafe { oracle_codec_free(handle) };
            assert_eq!(codec.decode(decode_input), expected, "decode {tbl:?}");

            if reverse {
                let encode_input = &expected;
                let handle = oracle_codec(tbl, true).unwrap();
                let expected = codec_output(handle, true, encode_input);
                unsafe { oracle_codec_free(handle) };
                assert_eq!(codec.encode(encode_input), expected, "encode {tbl:?}");
            }
        }
    }
}

/// Initializes the C `lineBuffer` (and ours) so malformed lines do not observe
/// uninitialized bytes, then appends the payload.
fn with_line_prefix(payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![b'A'; 127];
    bytes.push(b'\n');
    bytes.extend_from_slice(payload);
    bytes
}

#[test]
fn text_codec_fixed_tables_match_c() {
    let tables: &[&[u8]] = &[
        b"41=AB\n42=CD\n",
        b"41=AB\n4142=XY\n",
        b"41=AB\n*\n\\\n/\n",
        b"41=AB\n42=\n",
        b"A=41\nB=42\n",
        b"",
        b"\n\n\r\n",
    ];
    let mut rng = Rng::new(0xABCD_EF01);
    for tbl in tables {
        for reverse in [false, true] {
            let mut input: Vec<u8> = (0..64).map(|_| rng.byte()).collect();
            input.extend_from_slice(b"AB");
            codec_matches(&with_line_prefix(tbl), &input, reverse);
        }
    }
}

#[test]
fn text_codec_random_tables_match_c() {
    let mut rng = Rng::new(0xBCDE_F012);
    for _ in 0..200 {
        let mappings = 1 + rng.range(8);
        let mut tbl = Vec::new();
        let mut keys = Vec::new();
        for _ in 0..mappings {
            let key_len = 1 + rng.range(4);
            let key: Vec<u8> = (0..key_len).map(|_| rng.byte()).collect();
            let value_len = rng.range(5);
            let value: Vec<u8> = (0..value_len)
                .map(|_| b'A' + (rng.range(26) as u8))
                .collect();
            for byte in &key {
                tbl.extend_from_slice(format!("{byte:02X}").as_bytes());
            }
            tbl.push(b'=');
            tbl.extend_from_slice(&value);
            tbl.push(b'\n');
            keys.push((key, value));
        }

        let mut input: Vec<u8> = Vec::new();
        for _ in 0..40 {
            let (key, value) = &keys[rng.range(keys.len())];
            if rng.next_u32() & 1 == 0 {
                input.extend_from_slice(key);
            } else {
                input.extend_from_slice(value);
            }
            input.push(rng.byte());
        }

        let tbl = with_line_prefix(&tbl);
        for reverse in [false, true] {
            codec_matches(&tbl, &input, reverse);
        }
    }
}

#[test]
fn text_codec_invalid_tables_match_c() {
    let mut rng = Rng::new(0xCDEF_0123);
    let fixed: &[&[u8]] = &[
        b"zz\n",
        b"41x\n",
        b"41=\nZZ\n",
        b"=41\n",
        b"1=2\n",
        b"41=41=42\n",
        b"***\n",
    ];
    for tbl in fixed {
        for reverse in [false, true] {
            codec_matches(&with_line_prefix(tbl), b"AB", reverse);
        }
    }
    for _ in 0..300 {
        let length = rng.range(40);
        let tbl: Vec<u8> = (0..length).map(|_| rng.byte()).collect();
        for reverse in [false, true] {
            codec_matches(&with_line_prefix(&tbl), b"AB", reverse);
        }
    }
}

#[test]
fn gbk_to_utf8_matches_c() {
    let mut rng = Rng::new(0xDEF0_1234);
    let fixed: &[&[u8]] = &[
        b"hello",
        b"\x80",
        b"\xFF",
        b"\xB0\xA1",
        b"\xB0\xA1\x80",
        b"\x81\x40",
        b"\xFE\xFE",
        b"\x82\x40\x82\xA1",
        b"abc\xB0\xA1xyz",
    ];
    for input in fixed {
        let mut expected = vec![0u8; input.len() * 4 + 8];
        let length = unsafe {
            oracle_gbk_to_utf8(
                input.as_ptr(),
                input.len(),
                expected.as_mut_ptr(),
                expected.len(),
            )
        };
        assert_ne!(length, usize::MAX);
        expected.truncate(length);
        assert_eq!(
            util_extra::text_codec::gbk_to_utf8(input),
            expected,
            "gbk {input:02X?}"
        );
    }
    for _ in 0..500 {
        let length = rng.range(30);
        let input: Vec<u8> = (0..length).map(|_| rng.byte()).collect();
        let mut expected = vec![0u8; input.len() * 4 + 8];
        let length = unsafe {
            oracle_gbk_to_utf8(
                input.as_ptr(),
                input.len(),
                expected.as_mut_ptr(),
                expected.len(),
            )
        };
        assert_ne!(length, usize::MAX);
        expected.truncate(length);
        assert_eq!(
            util_extra::text_codec::gbk_to_utf8(&input),
            expected,
            "gbk {input:02X?}"
        );
    }
}

#[test]
fn utf8_char_matches_c() {
    let mut rng = Rng::new(0xEF01_2345);
    for _ in 0..2000 {
        let length = 1 + rng.range(8);
        let input: Vec<u8> = (0..length).map(|_| rng.byte()).collect();
        let mut c_consumed = 0;
        let c_value = unsafe { oracle_utf8_char(input.as_ptr(), input.len(), &mut c_consumed) };
        let (value, consumed) = unicode::utf8_char(&input);
        assert_eq!(
            (value, consumed),
            (c_value, c_consumed),
            "utf8 {input:02X?}"
        );
    }
}

#[test]
fn utf16_char_matches_c() {
    let mut rng = Rng::new(0xF012_3456);
    for _ in 0..2000 {
        let units = 1 + rng.range(6);
        let input: Vec<u16> = (0..units).map(|_| rng.next_u32() as u16).collect();
        let mut c_consumed = 0;
        let c_value = unsafe { oracle_utf16_char(input.as_ptr(), input.len(), &mut c_consumed) };
        let (value, consumed_units) = unicode::utf16_char(&input);
        assert_eq!(
            (value, consumed_units * 2),
            (c_value, c_consumed),
            "utf16 {input:04X?}"
        );
    }
}

#[test]
fn utf32_encoding_matches_c() {
    let mut rng = Rng::new(0x0123_4567);
    for _ in 0..3000 {
        let unichar = rng.next_u32();
        let mut c_utf8 = [0u8; 4];
        let mut rust_utf8 = [0u8; 4];
        let c_len = unsafe { oracle_to_utf8(unichar, c_utf8.as_mut_ptr()) };
        let rust_len = unicode::to_utf8(unichar, &mut rust_utf8);
        assert_eq!(rust_len, c_len, "to_utf8 {unichar:#X}");
        assert_eq!(
            rust_utf8[..rust_len],
            c_utf8[..c_len],
            "to_utf8 {unichar:#X}"
        );

        let mut c_utf16 = [0u16; 2];
        let mut rust_utf16 = [0u16; 2];
        let c_len = unsafe { oracle_to_utf16(unichar, c_utf16.as_mut_ptr()) };
        let rust_len = unicode::to_utf16(unichar, &mut rust_utf16);
        assert_eq!(rust_len, c_len, "to_utf16 {unichar:#X}");
        assert_eq!(
            rust_utf16[..rust_len],
            c_utf16[..c_len],
            "to_utf16 {unichar:#X}"
        );
    }
}

#[test]
fn mapped_memory_fill_and_copy() {
    let mut memory = MappedMemory::anonymous(8);
    memory.fill(0xA5);
    assert_eq!(memory.as_slice(), &[0xA5; 8]);

    assert_eq!(memory.copy_from(b"abc"), 3);
    assert_eq!(&memory[..4], b"abc\xA5");
    assert_eq!(memory.len(), 8);

    assert_eq!(memory.copy_from(&[1u8; 16]), 8);
    assert_eq!(memory.as_slice(), &[1u8; 8]);
    assert!(!memory.is_empty());
    MappedMemory::anonymous(0).free();
}

#[test]
fn text_codec_round_trips() {
    let codec = TextCodec::from_tbl_bytes(b"41=AB\n42=CD\n*0A\n\\0B\n/0C\n", true).unwrap();
    assert_eq!(codec.decode(&[0x41, 0x42]), b"ABCD");
    assert_eq!(codec.encode(b"ABCD"), vec![0x41, 0x42]);
    assert_eq!(codec.decode(b"AB"), b"ABCD");
    assert_eq!(codec.decode(&[0x0A]), b"\n");
    assert_eq!(codec.encode(b"\n"), vec![0x0A]);
    assert_eq!(codec.decode(&[0x0B]), vec![0x1E]);
    assert_eq!(codec.encode(&[0x1E]), vec![0x0B]);
    assert_eq!(codec.encode(&[0x99, 0x0A]), vec![0x0A]);
}
