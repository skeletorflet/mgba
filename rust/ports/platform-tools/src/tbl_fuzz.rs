//! Port of `src/platform/test/tbl-fuzz-main.c`.
//!
//! The C program is a decoder driver: it loads a `.tbl` table, then feeds every byte of a
//! second file through `TextCodecAdvance`, and finishes with `TextCodecFinish`. The table
//! implementation (`src/util/text-codec.c`) is not platform code and is not duplicated here;
//! [`TblDecoder`] is the seam the driver uses, and [`run`] ports the argument validation,
//! byte-at-a-time loop and 128-byte line buffer.
//!
//! Seams:
//! - `TextCodecLoadTBL` is the caller's loader, receiving the table file's bytes.
//! - `VFileOpen` failures return 1 here. The C code dereferences the null file and crashes,
//!   so there is no observable exit status to preserve.

use std::fs::File;
use std::io::Read;

/// `uint8_t lineBuffer[128]`.
pub const LINE_BUFFER_LEN: usize = 128;

/// `main`'s `argc != 3` check: program name, table, input.
pub const EXPECTED_ARGC: usize = 3;

/// A loaded text codec iteration (`struct TextCodecIterator`).
pub trait TblDecoder {
    /// `TextCodecAdvance(iter, byte, lineBuffer, sizeof(lineBuffer))`.
    fn advance(&mut self, byte: u8, line: &mut [u8]) -> isize;
    /// `TextCodecFinish(iter, lineBuffer, sizeof(lineBuffer))`.
    fn finish(&mut self, line: &mut [u8]) -> isize;
}

/// Port of `main`.
///
/// `load` receives the table file's bytes and returns the decoder, like
/// `TextCodecLoadTBL(&codec, vf, true)`. Returns 0 after a completed decode and 1 for the
/// argument-count or file-open failures.
pub fn run<F>(argv: &[String], load: F) -> i32
where
    F: FnOnce(&[u8]) -> Option<Box<dyn TblDecoder>>,
{
    if argv.len() != EXPECTED_ARGC {
        return 1;
    }

    let Ok(table) = std::fs::read(&argv[1]) else {
        return 1;
    };
    let Some(mut decoder) = load(&table) else {
        return 1;
    };
    let Ok(mut input) = File::open(&argv[2]) else {
        return 1;
    };

    let mut line = [0u8; LINE_BUFFER_LEN];
    let mut chunk = [0u8; 4096];
    loop {
        let Ok(read) = input.read(&mut chunk) else {
            return 1;
        };
        if read == 0 {
            break;
        }
        for &byte in &chunk[..read] {
            let _ = decoder.advance(byte, &mut line);
        }
    }
    let _ = decoder.finish(&mut line);
    0
}
