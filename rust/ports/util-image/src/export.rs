//! Palette exporters from `src/util/image/export.c`: RIFF PAL and JASC/ACT.

use std::io::{self, Write};

use crate::format::{b8, g8, r8};

/// Writes a RIFF PAL file, mirroring `mPaletteExportRIFF`.
///
/// The C function reports `false` both for an oversized palette and for a short write; this port
/// uses `InvalidInput` for the former and propagates I/O errors for the latter.
pub fn palette_export_riff<W: Write>(writer: &mut W, colors: &[u16]) -> io::Result<()> {
    let entries = u32::try_from(colors.len()).map_err(|_| invalid_input())?;
    if entries > 0xFFFF {
        return Err(invalid_input());
    }
    let chunk_size = 4 + 4 * entries;
    let size = chunk_size + 12;

    writer.write_all(b"RIFF")?;
    write_u32_le(writer, size)?;
    writer.write_all(b"PAL ")?;

    writer.write_all(b"data")?;
    write_u32_le(writer, chunk_size)?;
    write_u16_le(writer, 0x0300)?;
    write_u16_le(writer, entries as u16)?;
    for &color in colors {
        writer.write_all(&[r8(color), g8(color), b8(color), 0])?;
    }
    Ok(())
}

/// Writes an ACT palette padded to 256 entries, mirroring `mPaletteExportACT`.
pub fn palette_export_act<W: Write>(writer: &mut W, colors: &[u16]) -> io::Result<()> {
    if colors.len() > 256 {
        return Err(invalid_input());
    }
    for &color in colors {
        writer.write_all(&[r8(color), g8(color), b8(color)])?;
    }
    for _ in colors.len()..256 {
        writer.write_all(&[0, 0, 0])?;
    }
    Ok(())
}

fn invalid_input() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "palette entry count out of range",
    )
}

fn write_u32_le<W: Write>(writer: &mut W, value: u32) -> io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}

fn write_u16_le<W: Write>(writer: &mut W, value: u16) -> io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}
