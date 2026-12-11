//! Differential tests for the GBA HLE BIOS port.
//!
//! The C oracle links the unmodified `src/gba/hle-bios.c`; each test compares the Rust image with
//! the C `hleBios` array: every byte of the 16 KiB image, the exception vector instructions and
//! their decoded targets, all 43 SWI trampoline addresses, the image's nonzero extent, and the
//! alignment/layout invariants.

use gba_hle_bios::{
    BIOS_SIZE, EXCEPTION_VECTOR_COUNT, EXCEPTION_VECTORS, EXCEPTION_VECTORS_SIZE, ExceptionVector,
    HleBios, IMAGE, INITIALIZED_SIZE, SWI_COUNT, SWI_TABLE_END, SWI_TABLE_OFFSET, SWI_VECTORS,
    branch_target, is_branch,
};

unsafe extern "C" {
    fn oracle_hle_bios_size() -> usize;
    fn oracle_hle_bios_image(out: *mut u8);
}

fn c_image() -> [u8; BIOS_SIZE] {
    let size = unsafe { oracle_hle_bios_size() };
    assert_eq!(size, BIOS_SIZE, "C hleBios size");
    let mut image = [0u8; BIOS_SIZE];
    unsafe { oracle_hle_bios_image(image.as_mut_ptr()) };
    image
}

fn word(image: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(image[offset..offset + 4].try_into().unwrap())
}

#[test]
fn full_image_matches_c_byte_for_byte() {
    let rust = HleBios::new().build();
    let c = c_image();
    if let Some(index) = rust.iter().zip(c.iter()).position(|(a, b)| a != b) {
        panic!(
            "image mismatch at {index:#06X}: rust {rust:02X?} != c {c:02X?}",
            index = index,
            rust = rust[index],
            c = c[index]
        );
    }
    assert_eq!(rust, c);
    assert_eq!(rust, IMAGE);
}

#[test]
fn image_size_and_zero_fill() {
    let rust = HleBios.build();
    assert_eq!(rust.len(), BIOS_SIZE);
    assert_eq!(BIOS_SIZE, 0x4000);
    assert_eq!(INITIALIZED_SIZE, 0x48C);

    // The committed C initializer ends exactly at INITIALIZED_SIZE; the tail is zero-filled.
    let c = c_image();
    assert!(rust[INITIALIZED_SIZE..].iter().all(|&byte| byte == 0));
    assert!(c[INITIALIZED_SIZE..].iter().all(|&byte| byte == 0));
    assert_ne!(rust[INITIALIZED_SIZE - 1], 0, "last initialized byte");
}

#[test]
fn exception_vectors_match_c_and_decode_to_aligned_targets() {
    let rust = HleBios::new().build();
    let c = c_image();
    assert_eq!(EXCEPTION_VECTOR_COUNT, 8);
    assert_eq!(EXCEPTION_VECTORS_SIZE, 0x20);

    for (index, &expected) in EXCEPTION_VECTORS.iter().enumerate() {
        let offset = index * 4;
        let instruction = word(&rust, offset);
        assert_eq!(instruction, expected, "vector {index} constant");
        assert_eq!(instruction, word(&c, offset), "vector {index} vs C");

        if index == ExceptionVector::Reserved as usize {
            assert_eq!(instruction, 0xE1A0_0000, "reserved slot is NOP");
            continue;
        }

        assert!(
            is_branch(instruction),
            "vector {index} ({instruction:#010X}) is not a B instruction"
        );
        let target = branch_target(instruction, offset);
        assert_eq!(
            target,
            branch_target(word(&c, offset), offset),
            "vector {index} target vs C"
        );
        assert_eq!(target % 4, 0, "vector {index} target alignment");
        assert!(
            (target as usize) < INITIALIZED_SIZE,
            "vector {index} target {target:#X} outside initialized image"
        );
    }

    // The SWI vector has to enter the dispatcher at the start of the code after the vectors.
    assert_eq!(
        branch_target(
            word(&rust, ExceptionVector::SoftwareInterrupt.offset()),
            0x08
        ),
        0x40
    );
}

#[test]
fn swi_trampoline_table_matches_c_and_is_well_formed() {
    let rust = HleBios::new().build();
    let c = c_image();

    assert_eq!(SWI_COUNT, 0x2B);
    assert_eq!(SWI_TABLE_OFFSET, 0xD4);
    assert_eq!(SWI_TABLE_END, 0x180);
    assert_eq!(SWI_TABLE_OFFSET % 4, 0, "table alignment");

    for (index, &expected) in SWI_VECTORS.iter().enumerate() {
        let offset = SWI_TABLE_OFFSET + index * 4;
        let entry = word(&rust, offset);
        assert_eq!(entry, expected, "SWI {index:#04X} constant");
        assert_eq!(entry, word(&c, offset), "SWI {index:#04X} vs C");

        assert_eq!(entry as usize % 4, 0, "SWI {index:#04X} target alignment");
        assert!(
            entry >= SWI_TABLE_END as u32,
            "SWI {index:#04X} target {entry:#X} runs back into the table"
        );
        assert!(
            (entry as usize) < INITIALIZED_SIZE,
            "SWI {index:#04X} target {entry:#X} outside initialized image"
        );
        // Each target must be a real instruction, not padding.
        assert!(
            rust[entry as usize..entry as usize + 4]
                .iter()
                .any(|&byte| byte != 0),
            "SWI {index:#04X} target {entry:#X} points at zero fill"
        );
    }
}

#[test]
fn swi_handler_and_trampolines_match_c() {
    let rust = HleBios::new().build();
    let c = c_image();

    // The dispatcher lives between the vectors and the table; the instructions it executes and
    // the literal it loads the table base from must match the C blob.
    assert_eq!(
        &rust[EXCEPTION_VECTORS_SIZE..SWI_TABLE_OFFSET],
        &c[EXCEPTION_VECTORS_SIZE..SWI_TABLE_OFFSET]
    );

    // Every trampoline body (four bytes at each distinct target) must round-trip.
    for &entry in &SWI_VECTORS {
        let start = entry as usize;
        assert_eq!(
            &rust[start..start + 4],
            &c[start..start + 4],
            "SWI target {entry:#X} instruction"
        );
    }
}

#[test]
fn builder_is_deterministic() {
    let first = HleBios::new().build();
    let second = HleBios.build();
    assert_eq!(first, second);
    assert_eq!(HleBios::new(), HleBios);
}
