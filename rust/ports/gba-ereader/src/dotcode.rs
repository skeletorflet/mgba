//! Dot-code image generator: the Rust port of `tools/make-dotcode.py`.
//!
//! The scanner tests and the frontend's smoke check need a dot-code image whose decoded blocks
//! are known. This module renders a raw block stream (or one of the binary card sizes the
//! emulator interleaves itself) into the same black-on-white geometry `make-dotcode.py` prints:
//! two dots of white padding around a transposed grid of 35-column blocks with shared anchors.

/// `tools/make-dotcode.py`'s `alignment` array, as written along the block's top and bottom
/// rows.
const ALIGNMENT: [bool; 35] = [
    true, true, true, true, true, false, false, false, true, false, true, false, true, false, true,
    false, true, false, true, false, false, true, false, true, false, true, false, true, false,
    true, false, true, false, false, false,
];

/// `tools/make-dotcode.py`'s 5x5 anchor.
const ANCHOR: [[bool; 5]; 5] = [
    [false, true, true, true, false],
    [true, true, true, true, true],
    [true, true, true, true, true],
    [true, true, true, true, true],
    [false, true, true, true, false],
];

/// A rendered dot-code image: 8-bit grayscale, 0 black (dot) and 255 white (paper).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DotcodeImage {
    /// Image width in pixels.
    pub width: usize,
    /// Image height in pixels.
    pub height: usize,
    /// Row-major pixels.
    pub pixels: Vec<u8>,
}

impl DotcodeImage {
    /// A copy of the image surrounded by `margin` pixels of white paper. The C scanner's size
    /// filter expects the anchors to sit well inside the 400-pixel working image, which a bare
    /// dot-code strip only does with a border around it.
    #[must_use]
    pub fn with_margin(&self, margin: usize) -> Self {
        let width = self.width + margin * 2;
        let height = self.height + margin * 2;
        let mut pixels = vec![255u8; width * height];
        for y in 0..self.height {
            let destination = (y + margin) * width + margin;
            pixels[destination..destination + self.width]
                .copy_from_slice(&self.pixels[y * self.width..(y + 1) * self.width]);
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// The image as PNG bytes (`png` feature of the `image` crate is enabled by this crate).
    ///
    /// # Panics
    ///
    /// Panics only when the image is too large for the PNG encoder's 32-bit dimensions.
    #[must_use]
    pub fn to_png(&self) -> Vec<u8> {
        use image::ImageEncoder;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                &self.pixels,
                self.width as u32,
                self.height as u32,
                image::ExtendedColorType::L8,
            )
            .expect("in-memory PNG encoding cannot fail");
        png
    }
}

/// Converts a binary card image (1344 or 2112 bytes) into the interleaved raw block stream the
/// dot code stores: 48-byte fragments get 16 Reed-Solomon bytes, the stream is padded to a
/// 102-byte grid, and each 104-byte block begins with two bytes of the RS-protected header.
///
/// Any other input is returned unchanged, matching `tools/make-dotcode.py`.
#[must_use]
pub fn raw_from_binary(data: &[u8]) -> Option<Vec<u8>> {
    // The two protected headers are the C constants `_eReaderScanCard` reads for these sizes.
    let protected_header = match data.len() {
        1344 => crate::BLOCK_HEADER[0],
        2112 => crate::BLOCK_HEADER[1],
        _ => return Some(data.to_vec()),
    };

    let chunks: Vec<&[u8]> = data.chunks(48).collect();
    let mut parities = vec![[0u8; 16]; chunks.len()];
    for (chunk, parity) in chunks.iter().zip(parities.iter_mut()) {
        crate::reed_solomon(chunk, parity);
    }
    // `tools/make-dotcode.py` flattens the (64, chunks) matrix row-major, so the stream is
    // interleaved across fragments: all fragments' byte 0, then byte 1, and so on.
    let mut payload = Vec::with_capacity(chunks.len() * 64);
    for byte in 0..64 {
        for (chunk, parity) in chunks.iter().zip(parities.iter()) {
            payload.push(if byte < 48 {
                chunk[byte]
            } else {
                parity[byte - 48]
            });
        }
    }
    let rows = payload.len().div_ceil(102);
    let mut raw = vec![0u8; rows * 104];
    for row in 0..rows {
        let pair = (row * 2) % protected_header.len();
        raw[row * 104..row * 104 + 2].copy_from_slice(&protected_header[pair..pair + 2]);
        for column in 0..102 {
            raw[row * 104 + 2 + column] = payload.get(row * 102 + column).copied().unwrap_or(0);
        }
    }
    Some(raw)
}

/// Renders a card as a dot-code image, scaling every dot to `scale` by `scale` pixels.
///
/// `data` is either a raw block stream (a multiple of 104 bytes, the sizes
/// `Ereader::queue_card` accepts) or a 1344/2112-byte binary card, which is interleaved first.
/// Returns `None` for an empty stream, a length that is not a whole number of blocks, or a block
/// count with no entry in the address table.
#[must_use]
pub fn render_card(data: &[u8], scale: usize) -> Option<DotcodeImage> {
    let raw = raw_from_binary(data)?;
    let blocks = raw.len() / 104;
    if scale == 0 || blocks == 0 || raw.len() % 104 != 0 {
        return None;
    }
    let base = if blocks == 18 { 1 } else { 25 };
    if base + blocks > crate::ADDRESS_CODES.len() {
        return None;
    }

    const WIDTH: usize = 35;
    const HEIGHT: usize = 36;
    const MARGIN: usize = 2;
    let grid_width = WIDTH * blocks + MARGIN * 2 + 1;
    let grid_height = HEIGHT + MARGIN * 2;
    let mut cells = vec![false; grid_width * grid_height];
    let mut set = |x: usize, y: usize| cells[y * grid_width + x] = true;

    for index in 0..=blocks {
        let left = index * WIDTH;
        for (y, row) in ANCHOR.iter().enumerate() {
            for (x, &on) in row.iter().enumerate() {
                if on {
                    set(left + x, y);
                    set(left + x, HEIGHT + MARGIN * 2 - 5 + y);
                }
            }
        }
        set(left + MARGIN, MARGIN + 5);
        let address = crate::ADDRESS_CODES[base + index];
        for bit in 0..16 {
            if (address >> (15 - bit)) & 1 != 0 {
                set(left + MARGIN, MARGIN + 14 + bit);
            }
        }
    }

    for index in 0..blocks {
        let left = index * WIDTH;
        for (offset, &dot) in ALIGNMENT.iter().enumerate() {
            if dot {
                set(left + offset, MARGIN);
                set(left + offset, HEIGHT + MARGIN - 1);
            }
        }

        let mut bits = [false; 104 * 10];
        for (byte_index, &byte) in raw[index * 104..(index + 1) * 104].iter().enumerate() {
            let high = crate::NYBBLE_5BIT[usize::from(byte >> 4)];
            let low = crate::NYBBLE_5BIT[usize::from(byte & 0xF)];
            for (bit, &value) in high.iter().enumerate() {
                bits[byte_index * 10 + bit] = value != 0;
            }
            for (bit, &value) in low.iter().enumerate() {
                bits[byte_index * 10 + 5 + bit] = value != 0;
            }
        }

        let mut offset = 0;
        for y in 0..3 {
            for x in 0..26 {
                if bits[offset] {
                    set(left + MARGIN + 5 + x, MARGIN + 2 + y);
                }
                offset += 1;
            }
        }
        for y in 0..26 {
            for x in 0..34 {
                if bits[offset] {
                    set(left + MARGIN + 1 + x, MARGIN + 5 + y);
                }
                offset += 1;
            }
        }
        for y in 0..3 {
            for x in 0..26 {
                if bits[offset] {
                    set(left + MARGIN + 5 + x, MARGIN + 31 + y);
                }
                offset += 1;
            }
        }
    }
    drop(set);

    let image_width = (grid_width + 4) * scale;
    let image_height = (grid_height + 4) * scale;
    let mut pixels = vec![255u8; image_width * image_height];
    for y in 0..grid_height {
        for x in 0..grid_width {
            if !cells[y * grid_width + x] {
                continue;
            }
            for scale_y in 0..scale {
                let row = (y + 2) * scale + scale_y;
                let start = row * image_width + (x + 2) * scale;
                pixels[start..start + scale].fill(0);
            }
        }
    }
    Some(DotcodeImage {
        width: image_width,
        height: image_height,
        pixels,
    })
}
