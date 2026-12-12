//! Host-side e-Reader card scanning for the Tools menu and the headless smoke run.
//!
//! `Tools > Scan e-Reader dotcodes…` runs [`scan_image`], then the window hands the decoded raw
//! block stream to [`crate::emulator::Emulator::queue_ereader_card`], the frontend seam for
//! `GBACartEReaderQueueCard`. [`smoke`] exercises the same path without a card photo: it renders
//! a dot-code image from a synthetic card with [`gba_ereader::dotcode`], decodes it through the
//! PNG loader and queues the result on a synthetic Game Boy Advance.

use std::path::Path;

use gba_ereader::dotcode;
use gba_ereader::scan::Scan;

/// Decodes the card in an image file to the raw dot-code blocks the e-Reader consumes.
///
/// `Scan::raw_card(false)` mirrors `EReaderScanSaveRaw`'s non-strict mode: a dot group that is
/// not one of the 16 valid patterns becomes `0xF` instead of rejecting the whole card.
pub fn scan_image(path: &Path) -> Result<Vec<u8>, String> {
    let mut scan = Scan::load_image_file(path).map_err(|error| error.to_string())?;
    if !scan.scan_card() {
        return Err(format!(
            "no e-Reader dot-code grid found in the {}x{} image ({} anchors, {} blocks)",
            scan.width,
            scan.height,
            scan.anchors().len(),
            scan.blocks().len()
        ));
    }
    let raw = scan
        .raw_card(false)
        .ok_or_else(|| "the scan produced no card blocks".to_owned())?;
    Ok(raw)
}

/// Renders a synthetic card, decodes the PNG, compares the bytes and queues the card.
pub fn smoke() -> Result<(), String> {
    let card: Vec<u8> = (0..18 * 104)
        .map(|index| ((index * 43 + 5) & 0xFF) as u8)
        .collect();
    // `tools/make-dotcode.py`'s geometry plus the white margin a photographed strip has.
    let image = dotcode::render_card(&card, 1)
        .ok_or_else(|| "cannot render the synthetic e-Reader card".to_owned())?
        .with_margin(12);
    let path = std::env::temp_dir().join(format!(
        "mgba-ui-ereader-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    std::fs::write(&path, image.to_png())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    let scanned = scan_image(&path);
    let _ = std::fs::remove_file(&path);
    let decoded = scanned?;
    if decoded != card {
        return Err(format!(
            "the generated dot-code image decoded to {} bytes instead of {}",
            decoded.len(),
            card.len()
        ));
    }
    // The raw export path: the decoded block stream written to disk, read back byte for byte.
    let raw_path = std::env::temp_dir().join(format!(
        "mgba-ui-ereader-{}-{}.bin",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    std::fs::write(&raw_path, &decoded)
        .map_err(|error| format!("cannot write {}: {error}", raw_path.display()))?;
    let exported = std::fs::read(&raw_path)
        .map_err(|error| format!("cannot read {}: {error}", raw_path.display()))?;
    let _ = std::fs::remove_file(&raw_path);
    if exported != decoded {
        return Err(format!(
            "the raw export changed the card ({} vs {} bytes)",
            decoded.len(),
            exported.len()
        ));
    }
    let mut system = gba_core::GbaSystem::new();
    if !system.queue_ereader_card(&decoded) {
        return Err("the e-Reader rejected the queued card".to_owned());
    }
    println!(
        "e-Reader scan: decode + raw export ok ({} blocks, {} bytes, queued)",
        decoded.len() / 104,
        decoded.len()
    );
    Ok(())
}
