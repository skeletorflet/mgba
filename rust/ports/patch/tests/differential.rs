//! Differential tests for the IPS/UPS/BPS players against `src/util/patch*.c`.

use std::ffi::c_void;

use patch::{IPS_MAX_OUTPUT, Patch};

unsafe extern "C" {
    fn oracle_patch_load(data: *const u8, size: usize) -> *mut c_void;
    fn oracle_patch_free(handle: *mut c_void);
    fn oracle_patch_output_size(handle: *mut c_void, in_size: usize) -> usize;
    fn oracle_patch_apply(
        handle: *mut c_void,
        input: *const u8,
        in_size: usize,
        out: *mut u8,
        out_size: usize,
    ) -> i32;
    fn oracle_crc32(data: *const u8, size: usize) -> u32;
}

fn crc32(data: &[u8]) -> u32 {
    // SAFETY: the oracle only reads `data.len()` bytes at `data.as_ptr()`.
    unsafe { oracle_crc32(data.as_ptr(), data.len()) }
}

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
        if bound == 0 {
            0
        } else {
            self.next_u32() as usize % bound
        }
    }

    fn byte(&mut self) -> u8 {
        self.next_u32() as u8
    }
}

fn random_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len).map(|_| rng.byte()).collect()
}

fn head(bytes: &[u8]) -> String {
    let end = bytes.len().min(32);
    format!("{:?}", &bytes[..end])
}

/// Compare one load/apply operation with the C implementation.
///
/// `output` is pre-filled with `fill` in both implementations so partial writes on
/// failure are compared byte for byte as well.
fn check_case(
    case: &str,
    iteration: usize,
    patch_bytes: &[u8],
    input: &[u8],
    out_size: usize,
    fill: u8,
    expected: Option<&[u8]>,
) {
    let rust_patch = Patch::load(patch_bytes);
    // SAFETY: the oracle copies the bytes before returning.
    let handle = unsafe { oracle_patch_load(patch_bytes.as_ptr(), patch_bytes.len()) };
    let c_loaded = !handle.is_null();

    if rust_patch.is_err() || !c_loaded {
        assert_eq!(
            rust_patch.is_err(),
            !c_loaded,
            "{case} #{iteration} load mismatch: rust={:?} c={c_loaded} patch={}",
            rust_patch.as_ref().err(),
            head(patch_bytes)
        );
        return;
    }
    let rust_patch = rust_patch.expect("checked above");

    // SAFETY: `handle` is a live oracle patch.
    let c_output_size = unsafe { oracle_patch_output_size(handle, input.len()) };
    assert_eq!(
        rust_patch.output_size(input.len()),
        c_output_size,
        "{case} #{iteration} output size mismatch: patch={} input_len={}",
        head(patch_bytes),
        input.len()
    );

    let mut rust_output = vec![fill; out_size];
    let mut c_output = vec![fill; out_size];
    let rust_result = rust_patch.apply_to_buffer(input, &mut rust_output);
    // SAFETY: both buffers are valid for `out_size` bytes.
    let c_result = unsafe {
        oracle_patch_apply(
            handle,
            input.as_ptr(),
            input.len(),
            c_output.as_mut_ptr(),
            out_size,
        )
    } != 0;

    assert_eq!(
        rust_result.is_ok(),
        c_result,
        "{case} #{iteration} apply result mismatch: rust={rust_result:?} c={c_result} \
         patch={} in_len={} out_len={}",
        head(patch_bytes),
        input.len(),
        out_size
    );
    assert_eq!(
        rust_output,
        c_output,
        "{case} #{iteration} output mismatch: patch={} in_len={} out_len={}",
        head(patch_bytes),
        input.len(),
        out_size
    );
    if let (Some(expected), Ok(())) = (expected, &rust_result) {
        assert_eq!(
            rust_output, expected,
            "{case} #{iteration} valid patch produced the wrong output"
        );
    }

    // SAFETY: `handle` came from `oracle_patch_load` and is not used afterwards.
    unsafe { oracle_patch_free(handle) };
}

fn push_be24(out: &mut Vec<u8>, value: usize) {
    out.push((value >> 16) as u8);
    out.push((value >> 8) as u8);
    out.push(value as u8);
}

fn push_be16(out: &mut Vec<u8>, value: usize) {
    out.push((value >> 8) as u8);
    out.push(value as u8);
}

fn flip_random_byte(rng: &mut Rng, bytes: &mut [u8]) {
    if !bytes.is_empty() {
        let index = rng.range(bytes.len());
        bytes[index] = rng.byte();
    }
}

fn make_ips(rng: &mut Rng) -> Vec<u8> {
    let mut patch = b"PATCH".to_vec();
    let chunks = rng.range(7);
    for _ in 0..chunks {
        let offset = if rng.range(8) == 0 {
            rng.range(1 << 24)
        } else {
            rng.range(1 << 12)
        };
        if rng.range(4) == 0 {
            let run = 1 + rng.range(48);
            push_be24(&mut patch, offset);
            patch.extend_from_slice(&[0, 0]);
            push_be16(&mut patch, run);
            patch.push(rng.byte());
        } else {
            let size = 1 + rng.range(48);
            push_be24(&mut patch, offset);
            push_be16(&mut patch, size);
            patch.extend((0..size).map(|_| rng.byte()));
        }
    }
    if rng.range(5) != 0 {
        patch.extend_from_slice(b"EOF");
    }

    match rng.range(8) {
        0 => flip_random_byte(rng, &mut patch),
        1 => {
            let len = rng.range(patch.len() + 1);
            patch.truncate(len);
        }
        2 => patch.push(rng.byte()),
        3 => {
            for _ in 0..1 + rng.range(4) {
                flip_random_byte(rng, &mut patch);
            }
        }
        _ => {}
    }
    patch
}

fn ips_out_size(rng: &mut Rng, input_len: usize) -> usize {
    match rng.range(24) {
        0 => 0,
        1 => 1 + rng.range(16),
        2 => IPS_MAX_OUTPUT,
        3 => input_len,
        4 => rng.range(1 << 16),
        _ => rng.range(2048),
    }
}

#[test]
fn ips_random_differential() {
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    for iteration in 0..300 {
        let patch_bytes = make_ips(&mut rng);
        let input_len = rng.range(1024);
        let input = random_bytes(&mut rng, input_len);
        let out_size = ips_out_size(&mut rng, input.len());
        let fill = rng.byte();
        check_case("ips", iteration, &patch_bytes, &input, out_size, fill, None);
    }
}

/// Encode a UPS/BPS variable-length number.
fn encode_length(mut value: usize) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let low = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(low | 0x80);
            break;
        }
        value -= 1;
        out.push(low);
    }
    out
}

fn byte_at(bytes: &[u8], index: usize) -> u8 {
    bytes.get(index).copied().unwrap_or(0)
}

/// Encode the XOR differences between `input` (zero-extended) and `output`.
fn ups_diff(input: &[u8], output: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut position = 0;
    while position < output.len() {
        let mut equal = 0;
        while position + equal < output.len()
            && byte_at(input, position + equal) == output[position + equal]
        {
            equal += 1;
        }
        body.extend(encode_length(equal));
        position += equal;

        while position < output.len() {
            let delta = byte_at(input, position) ^ output[position];
            if delta == 0 {
                break;
            }
            body.push(delta);
            position += 1;
        }
        body.push(0);
        // The zero terminator doubles as the first equal byte after the run, which
        // the decoder consumes with its unconditional `++offset`.
        position += 1;
    }
    body
}

fn build_ups(input: &[u8], output: &[u8]) -> Vec<u8> {
    let mut patch = b"UPS1".to_vec();
    patch.extend(encode_length(input.len()));
    patch.extend(encode_length(output.len()));
    patch.extend(ups_diff(input, output));
    patch.extend_from_slice(&crc32(input).to_le_bytes());
    patch.extend_from_slice(&crc32(output).to_le_bytes());
    let checksum = crc32(&patch);
    patch.extend_from_slice(&checksum.to_le_bytes());
    patch
}

fn make_valid_ups(rng: &mut Rng) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let input_len = rng.range(300);
    let output_len = rng.range(300);
    let input = random_bytes(rng, input_len);
    let output = random_bytes(rng, output_len);
    (build_ups(&input, &output), input, output)
}

fn fix_patch_checksum(patch: &mut [u8]) {
    let split = patch.len() - 4;
    let checksum = crc32(&patch[..split]);
    patch[split..].copy_from_slice(&checksum.to_le_bytes());
}

fn mutate_ups(rng: &mut Rng, patch: &mut Vec<u8>) {
    match rng.range(6) {
        0 => {}
        1 => {
            let index = 4 + rng.range(patch.len() - 4);
            patch[index] = rng.byte();
            fix_patch_checksum(patch);
        }
        2 => {
            let len = 12 + rng.range(patch.len() - 12 + 1);
            patch.truncate(len);
            fix_patch_checksum(patch);
        }
        3 => {
            let index = patch.len() - 1 - rng.range(4);
            patch[index] ^= 0xFF;
        }
        4 => {
            for _ in 0..1 + rng.range(8) {
                let index = 4 + rng.range(patch.len() - 4);
                patch[index] = rng.byte();
            }
            fix_patch_checksum(patch);
        }
        _ => {
            let mut random = b"UPS1".to_vec();
            for _ in 0..12 + rng.range(64) {
                random.push(rng.byte());
            }
            fix_patch_checksum(&mut random);
            *patch = random;
        }
    }
}

fn ups_out_size(rng: &mut Rng, expected: usize) -> usize {
    match rng.range(8) {
        0 => 0,
        1 => 1 + rng.range(64),
        2 => expected,
        _ => rng.range(256),
    }
}

#[test]
fn ups_valid_differential() {
    let mut rng = Rng::new(0xD1B5_4A32_D192_ED03);
    for iteration in 0..200 {
        let (patch_bytes, input, output) = make_valid_ups(&mut rng);
        let loaded = Patch::load(&patch_bytes).expect("generated UPS patch must load");
        assert_eq!(loaded.output_size(input.len()), output.len());
        if let Err(error) = loaded.apply(&input, output.len()) {
            panic!(
                "UPS valid apply failed: {error:?} in={} out={} patch={}",
                input.len(),
                output.len(),
                head(&patch_bytes)
            );
        }
        check_case(
            "ups-valid",
            iteration,
            &patch_bytes,
            &input,
            output.len(),
            0,
            Some(&output),
        );
    }
}

#[test]
fn ups_mutated_differential() {
    let mut rng = Rng::new(0x94D0_49BB_1331_11EB);
    for iteration in 0..300 {
        let (mut patch_bytes, _, _) = make_valid_ups(&mut rng);
        mutate_ups(&mut rng, &mut patch_bytes);
        let input_len = rng.range(256);
        let input = random_bytes(&mut rng, input_len);
        let out_size = ups_out_size(&mut rng, input.len());
        let fill = rng.byte();
        check_case(
            "ups-fuzz",
            iteration,
            &patch_bytes,
            &input,
            out_size,
            fill,
            None,
        );
    }
}

#[test]
fn ups_bad_magic_or_checksum_is_rejected() {
    assert!(Patch::load(b"UPS1").is_err());
    assert!(Patch::load(b"UPS1\0\0\0\0").is_err());
    assert!(Patch::load(b"BPS1\0\0\0\0").is_err());
    assert!(Patch::load(b"NOPE\0\0\0\0").is_err());

    let (mut patch_bytes, _, _) = make_valid_ups(&mut Rng::new(12345));
    let last = patch_bytes.len() - 1;
    patch_bytes[last] ^= 0xFF;
    assert!(Patch::load(&patch_bytes).is_err());
}

fn build_bps(input: &[u8], output_len: usize, output_checksum: u32, body: &[u8]) -> Vec<u8> {
    let mut patch = b"BPS1".to_vec();
    patch.extend(encode_length(input.len()));
    patch.extend(encode_length(output_len));
    patch.extend(encode_length(0)); // metadata length
    patch.extend_from_slice(body);
    patch.extend_from_slice(&crc32(input).to_le_bytes());
    patch.extend_from_slice(&output_checksum.to_le_bytes());
    let checksum = crc32(&patch);
    patch.extend_from_slice(&checksum.to_le_bytes());
    patch
}

#[test]
fn bps_differential() {
    let mut rng = Rng::new(0xC0FF_EE00_1234_5678);

    // No commands: the output stays as the caller initialized it.
    let input = random_bytes(&mut rng, 32);
    let out_len = 24;
    let zeros = vec![0u8; out_len];
    let patch_bytes = build_bps(&input, out_len, crc32(&zeros), &[]);
    check_case(
        "bps-empty",
        0,
        &patch_bytes,
        &input,
        out_len,
        0,
        Some(&zeros),
    );

    // TargetRead copies literal bytes from the patch.
    let literal = random_bytes(&mut rng, 10);
    let command = encode_length(((literal.len() - 1) << 2) | 0x1);
    let mut body = command;
    body.extend_from_slice(&literal);
    let patch_bytes = build_bps(&input, literal.len(), crc32(&literal), &body);
    check_case(
        "bps-target-read",
        1,
        &patch_bytes,
        &input,
        literal.len(),
        0,
        Some(&literal),
    );

    // SourceRead copies from the same position in the input.
    let input = random_bytes(&mut rng, 20);
    let len = 12;
    let command = encode_length((len - 1) << 2);
    let patch_bytes = build_bps(&input, len, crc32(&input[..len]), &command);
    check_case(
        "bps-source-read",
        2,
        &patch_bytes,
        &input,
        len,
        0,
        Some(&input[..len]),
    );

    // SourceCopy copies from an offset within the input.
    let command = encode_length(((len - 1) << 2) | 0x2);
    let mut body = command;
    body.extend(encode_length(0)); // relative source offset 0
    let patch_bytes = build_bps(&input, len, crc32(&input[..len]), &body);
    check_case(
        "bps-source-copy",
        3,
        &patch_bytes,
        &input,
        len,
        0,
        Some(&input[..len]),
    );

    // TargetCopy copies from an earlier position in the output, bytewise.
    let literal = *b"abcd";
    let mut body = encode_length(((literal.len() - 1) << 2) | 0x1);
    body.extend_from_slice(&literal);
    body.extend(encode_length(((literal.len() - 1) << 2) | 0x3));
    body.extend(encode_length(0)); // relative target offset 0
    let expected = b"abcdabcd";
    let patch_bytes = build_bps(&input, expected.len(), crc32(expected), &body);
    check_case(
        "bps-target-copy",
        4,
        &patch_bytes,
        &input,
        expected.len(),
        0,
        Some(expected),
    );
}

#[test]
fn ips_known_chunks() {
    let mut patch_bytes = b"PATCH".to_vec();
    push_be24(&mut patch_bytes, 1);
    push_be16(&mut patch_bytes, 3);
    patch_bytes.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
    push_be24(&mut patch_bytes, 5);
    patch_bytes.extend_from_slice(&[0, 0]);
    push_be16(&mut patch_bytes, 2);
    patch_bytes.push(0x11);
    patch_bytes.extend_from_slice(b"EOF");

    let input = [1u8, 2, 3, 4];
    let expected = [1u8, 0xAA, 0xBB, 0xCC, 0, 0x11, 0x11, 0];
    check_case("ips-known", 0, &patch_bytes, &input, 8, 0, Some(&expected));
}

#[test]
fn ips_load_and_apply_convenience() {
    let patch = Patch::load(b"PATCHEOF").expect("valid empty IPS");
    assert_eq!(patch.format(), patch::PatchFormat::Ips);
    assert_eq!(patch.output_size(3), IPS_MAX_OUTPUT);

    let input = [1u8, 2, 3];
    let output = patch.apply(&input, 8).expect("apply");
    assert_eq!(&output[..3], &input);
    assert_eq!(&output[3..], &[0, 0, 0, 0, 0]);

    let mut buffer = vec![9u8; 8];
    patch.modify(&mut buffer).unwrap_err(); // 8 != 16 MiB
}
