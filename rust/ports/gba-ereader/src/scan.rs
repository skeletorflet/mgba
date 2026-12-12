//! Host-side e-Reader dot-code scanner: `struct EReaderScan` in `src/gba/cart/ereader.c`.
//!
//! The scanner is the half of the C file a frontend drives when it converts a photographed or
//! scanned card into a raw dot-code block stream. It loads RGB/RGBA/grayscale pixels, scales the
//! shorter image side to [`SCAN_SCALE`] pixels, detects the anchor blobs, groups them into
//! 36x36-dot blocks, samples each block, classifies its dots and emits the 104-byte blocks
//! [`crate::Ereader::queue_card`] accepts.
//!
//! Detection thresholds, kernel geometry and the grid sampling follow the C original exactly;
//! the only frontend divergence is the scaler. The C frontend calls `FFmpegScale` with
//! `SWS_BICUBIC`; this crate cannot depend on libswscale, so [`Scan`] resamples bilinearly. The
//! resampled buffer is public ([`Scan::buffer`]), so a caller that wants the C pipeline's
//! geometry for a fixed buffer can feed it back through [`Scan::from_scaled_gray`].

use std::fmt;
use std::path::Path;

/// `scan->scale`: the shorter image side after downsampling.
pub const SCAN_SCALE: u32 = 400;
/// Dots per block edge.
pub const BLOCK_DOTS: usize = 36;
/// Bytes per decoded block (`EREADER_BLOCK_SIZE` of the raw card image).
pub const BLOCK_BYTES: usize = 104;
/// Bits per decoded block.
pub const BLOCK_BITS: usize = 1040;

/// `EREADER_NYBBLE_LOOKUP`: 5-bit dot groups that decode to a nibble, `-1` for invalid groups.
const NYBBLE_LOOKUP: [i8; 32] = [
    0, 1, 2, -1, 4, 5, 6, -1, 8, 9, 10, -1, 12, 13, -1, -1, 15, 14, 3, -1, 11, -1, 7, -1, -1, -1,
    -1, -1, -1, -1, -1, -1,
];

/// `static const bool alignment[36]`.
const ALIGNMENT: [bool; 36] = [
    false, false, false, false, false, false, true, false, true, false, true, false, true, false,
    true, false, true, false, false, true, false, true, false, true, false, true, false, true,
    false, true, false, false, false, false, false, false,
];

/// A load/decode failure from [`Scan::load_image_file`] or [`Scan::load_image_bytes`].
#[derive(Debug)]
pub enum ScanError {
    /// Reading the file failed.
    Io(std::io::Error),
    /// The image crate could not decode the bytes.
    Image(image::ImageError),
    /// The image has a zero dimension.
    Empty,
    /// The image is too large for the scanner's 32-bit geometry.
    TooLarge,
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Image(error) => write!(f, "{error}"),
            Self::Empty => write!(f, "the image has a zero dimension"),
            Self::TooLarge => write!(f, "the image is too large to scan"),
        }
    }
}

impl std::error::Error for ScanError {}

/// `struct EReaderAnchor`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Anchor {
    /// `x`: centre column.
    pub x: f32,
    /// `y`: centre row.
    pub y: f32,
    /// `top`.
    pub top: f32,
    /// `bottom`.
    pub bottom: f32,
    /// `left`.
    pub left: f32,
    /// `right`.
    pub right: f32,
    /// `neighbors`, as indices into [`Scan::anchors`].
    pub neighbors: Vec<usize>,
}

/// `struct EReaderBlock`.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// `x[4]`: the four anchor columns, clockwise from the top-left anchor.
    pub x: [f32; 4],
    /// `y[4]`: the four anchor rows, clockwise from the top-left anchor.
    pub y: [f32; 4],
    /// `rawdots`: the sampled 36x36 grayscale dots.
    pub raw_dots: [u8; BLOCK_DOTS * BLOCK_DOTS],
    /// `histogram`: coarse threshold histogram of the sampled dots.
    pub histogram: [u32; 256],
    /// `threshold`: the black/white split used by [`Scan::scan_block`].
    pub threshold: u8,
    /// `min`: the scan's minimum, copied at block creation.
    pub min: u8,
    /// `max`: the scan's maximum, copied at block creation.
    pub max: u8,
    /// `errors`: alignment mismatches from the last [`Scan::scan_block`].
    pub errors: u32,
    /// `missing`: alignment dots that were absent.
    pub missing: u32,
    /// `extra`: alignment dots that were present.
    pub extra: u32,
    /// `hFlip`: the block was mirrored horizontally.
    pub h_flip: bool,
    /// `vFlip`: the block was mirrored vertically.
    pub v_flip: bool,
    /// `dots`: the sampled and orientation-corrected 36x36 dots.
    pub dots: [bool; BLOCK_DOTS * BLOCK_DOTS],
    /// `id`: the sector-0 address.
    pub id: u16,
    /// `next`: the sector-1 address (the next block in the chain).
    pub next: u16,
}

impl Default for Block {
    fn default() -> Self {
        Self {
            x: [0.0; 4],
            y: [0.0; 4],
            raw_dots: [0; BLOCK_DOTS * BLOCK_DOTS],
            histogram: [0; 256],
            threshold: 0,
            min: 0,
            max: 0,
            errors: 0,
            missing: 0,
            extra: 0,
            h_flip: false,
            v_flip: false,
            dots: [false; BLOCK_DOTS * BLOCK_DOTS],
            id: 0,
            next: 0,
        }
    }
}

/// `struct EReaderScan`.
///
/// The buffers and vectors the C code allocates by hand are owned here; dropping a `Scan` is
/// `EReaderScanDestroy`.
#[derive(Clone, Debug)]
pub struct Scan {
    /// `buffer`: the downsampled grayscale image the detector works on.
    pub buffer: Vec<u8>,
    /// `width`.
    pub width: u32,
    /// `height`.
    pub height: u32,
    src_buffer: Vec<u8>,
    /// `srcWidth`.
    pub src_width: u32,
    /// `srcHeight`.
    pub src_height: u32,
    /// `scale`: always [`SCAN_SCALE`] after loading.
    pub scale: u32,
    /// `min`.
    pub min: u8,
    /// `max`.
    pub max: u8,
    /// `mean`.
    pub mean: u8,
    /// `anchorThreshold`.
    pub anchor_threshold: u8,
    anchors: Vec<Anchor>,
    blocks: Vec<Block>,
}

impl Scan {
    fn empty(width: u32, height: u32) -> Self {
        Self {
            buffer: Vec::new(),
            width,
            height,
            src_buffer: Vec::new(),
            src_width: width,
            src_height: height,
            scale: SCAN_SCALE,
            min: 255,
            max: 0,
            mean: 128,
            anchor_threshold: 128,
            anchors: Vec::new(),
            blocks: Vec::new(),
        }
    }

    /// `EReaderScanLoadImage`: takes the third byte of every pixel (the C frontend passes a
    /// BGR-ordered `QImage` and the port keeps the same channel).
    ///
    /// # Panics
    ///
    /// Panics when `pixels` is shorter than `stride * height` or `stride` is narrower than
    /// `width * 3`.
    #[must_use]
    pub fn load_image_rgb(pixels: &[u8], width: u32, height: u32, stride: u32) -> Self {
        let scan = Self::load_channel(pixels, width, height, stride, 3);
        scan.finish_loading()
    }

    /// `EReaderScanLoadImageA`: RGBA input, third byte of every pixel.
    ///
    /// # Panics
    ///
    /// Panics when `pixels` is shorter than `stride * height` or `stride` is narrower than
    /// `width * 4`.
    #[must_use]
    pub fn load_image_rgba(pixels: &[u8], width: u32, height: u32, stride: u32) -> Self {
        let scan = Self::load_channel(pixels, width, height, stride, 4);
        scan.finish_loading()
    }

    /// `EReaderScanLoadImage8`: one grayscale byte per pixel.
    ///
    /// # Panics
    ///
    /// Panics when `pixels` is shorter than `stride * height` or `stride` is narrower than
    /// `width`.
    #[must_use]
    pub fn load_image_gray(pixels: &[u8], width: u32, height: u32, stride: u32) -> Self {
        assert!(
            stride >= width
                && pixels.len() >= stride as usize * height as usize
                && width > 0
                && height > 0,
            "grayscale image buffer is too small"
        );
        let mut scan = Self::empty(width, height);
        scan.src_buffer = vec![0; width as usize * height as usize];
        let width = width as usize;
        let stride = stride as usize;
        for y in 0..height as usize {
            let source = &pixels[y * stride..y * stride + width];
            let destination = &mut scan.src_buffer[y * width..y * width + width];
            destination.copy_from_slice(source);
        }
        scan.finish_loading()
    }

    fn load_channel(pixels: &[u8], width: u32, height: u32, stride: u32, channels: usize) -> Self {
        assert!(width > 0 && height > 0, "image dimensions must be non-zero");
        let bytes = width as usize * channels;
        assert!(
            stride as usize >= bytes && pixels.len() >= stride as usize * height as usize,
            "colour image buffer is too small"
        );
        let mut scan = Self::empty(width, height);
        scan.src_buffer = vec![0; width as usize * height as usize];
        let stride = stride as usize;
        let width_usize = width as usize;
        for y in 0..height as usize {
            let input = &pixels[y * stride..y * stride + bytes];
            let output = &mut scan.src_buffer[y * width_usize..y * width_usize + width_usize];
            for (x, destination) in output.iter_mut().enumerate() {
                *destination = input[x * channels + 2];
            }
        }
        scan
    }

    /// Scans an image already at the detector's working resolution: `pixels` is a row-major
    /// 8-bit grayscale buffer set to `width` by `height`, and `scale` starts at
    /// [`SCAN_SCALE`]. This is `_eReaderScanDownsample`'s output without the scaler, for callers
    /// that preprocess the image themselves.
    ///
    /// # Panics
    ///
    /// Panics when `pixels` is shorter than `width * height` or either dimension is zero.
    #[must_use]
    pub fn from_scaled_gray(pixels: &[u8], width: u32, height: u32) -> Self {
        assert!(
            width > 0 && height > 0 && pixels.len() >= width as usize * height as usize,
            "grayscale image buffer is too small"
        );
        let mut scan = Self::empty(width, height);
        scan.buffer = pixels[..width as usize * height as usize].to_vec();
        scan
    }

    fn finish_loading(mut self) -> Self {
        self.downsample();
        self
    }

    /// Decodes PNG or BMP bytes. Colour images use their third channel (as the C frontend's
    /// BGR input does); grayscale images are used directly. Images with other colour types are
    /// converted to RGBA (alpha present), grayscale or RGB first.
    pub fn load_image_bytes(bytes: &[u8]) -> Result<Self, ScanError> {
        let image = image::load_from_memory(bytes).map_err(ScanError::Image)?;
        Self::from_dynamic_image(&image)
    }

    /// Decodes a PNG or BMP file.
    pub fn load_image_file(path: impl AsRef<Path>) -> Result<Self, ScanError> {
        let bytes = std::fs::read(path).map_err(ScanError::Io)?;
        Self::load_image_bytes(&bytes)
    }

    fn from_dynamic_image(image: &image::DynamicImage) -> Result<Self, ScanError> {
        let width = image.width();
        let height = image.height();
        if width == 0 || height == 0 {
            return Err(ScanError::Empty);
        }
        if u64::from(width) * u64::from(height) * 4 >= u64::from(u32::MAX) {
            return Err(ScanError::TooLarge);
        }
        if image.color().has_alpha() {
            let rgba = image.to_rgba8();
            let stride = rgba.width() * 4;
            Ok(Self::load_image_rgba(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                stride,
            ))
        } else if matches!(image.color(), image::ColorType::L8 | image::ColorType::La8) {
            let gray = image.to_luma8();
            let stride = gray.width();
            Ok(Self::load_image_gray(
                gray.as_raw(),
                gray.width(),
                gray.height(),
                stride,
            ))
        } else {
            let rgb = image.to_rgb8();
            let stride = rgb.width() * 3;
            Ok(Self::load_image_rgb(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                stride,
            ))
        }
    }

    /// `_eReaderScanDownsample`: the shorter side becomes [`SCAN_SCALE`] and the other side is
    /// scaled proportionally with integer division, exactly as the C code computes it.
    fn downsample(&mut self) {
        self.scale = SCAN_SCALE;
        let src_width = self.src_width.max(1);
        let src_height = self.src_height.max(1);
        if src_width > src_height {
            self.height = SCAN_SCALE;
            self.width = (u64::from(src_width) * u64::from(SCAN_SCALE) / u64::from(src_height))
                .min(u64::from(u32::MAX)) as u32;
        } else {
            self.width = SCAN_SCALE;
            self.height = (u64::from(src_height) * u64::from(SCAN_SCALE) / u64::from(src_width))
                .min(u64::from(u32::MAX)) as u32;
        }
        let source = std::mem::take(&mut self.src_buffer);
        self.buffer = resample_gray(
            &source,
            self.src_width.max(1),
            self.src_height.max(1),
            self.width,
            self.height,
        );
        // `_eReaderScanDownsample` frees the source buffer.
        self.src_buffer = Vec::new();
    }

    /// `EReaderScanDetectParams`.
    pub fn detect_params(&mut self) {
        let mut product = 0.0f64;
        let mut min = 255u8;
        let mut max = 0u8;
        for &color in &self.buffer {
            product += (f64::from(color) + 1.0).ln();
            min = min.min(color);
            max = max.max(color);
        }
        self.min = min;
        self.max = max;
        let pixels = self.buffer.len();
        let mean = if pixels == 0 {
            0.0
        } else {
            (product / pixels as f64).exp()
        };
        self.mean = mean.clamp(0.0, 255.0) as u8;
        let threshold = (i32::from(self.max) - i32::from(self.mean)) / 2 + i32::from(self.min);
        self.anchor_threshold = threshold.clamp(0, 255) as u8;
    }

    /// `EReaderScanDetectAnchors`: convolve the image with a radial kernel and merge the pixels
    /// below the anchor threshold into blobs.
    pub fn detect_anchors(&mut self) {
        let width = self.width as usize;
        let height = self.height as usize;
        if width == 0 || height == 0 {
            return;
        }
        let dim = self.scale;
        let kernel_dim = (dim / 30) as usize;
        let kernel = radial_kernel(kernel_dim);
        let output = convolve_clamped(&self.buffer, width, height, &kernel, kernel_dim, kernel_dim);
        let merge = dim as f32 / 45.0;
        for y in 0..height {
            for x in 0..width {
                if output[y * width + x] >= self.anchor_threshold {
                    continue;
                }
                let mut merged = false;
                for anchor in &mut self.anchors {
                    let diff_x = anchor.x - x as f32;
                    let diff_y = anchor.y - y as f32;
                    let distance = diff_x.hypot(diff_y);
                    let radius =
                        ((anchor.right - anchor.left) * (anchor.bottom - anchor.top)).sqrt() / 2.0;
                    if radius + merge > distance {
                        let x = x as f32;
                        let y = y as f32;
                        if x < anchor.left {
                            anchor.left = x;
                        }
                        if x > anchor.right {
                            anchor.right = x;
                        }
                        if y < anchor.top {
                            anchor.top = y;
                        }
                        if y > anchor.bottom {
                            anchor.bottom = y;
                        }
                        anchor.x = (anchor.left + anchor.right) / 2.0;
                        anchor.y = (anchor.bottom + anchor.top) / 2.0;
                        merged = true;
                        break;
                    }
                }
                if !merged {
                    self.anchors.push(Anchor {
                        x: x as f32,
                        y: y as f32,
                        top: y as f32 - 0.5,
                        bottom: y as f32 + 0.5,
                        left: x as f32 - 0.5,
                        right: x as f32 + 0.5,
                        neighbors: Vec::new(),
                    });
                }
            }
        }
    }

    /// `EReaderScanFilterAnchors`.
    pub fn filter_anchors(&mut self) {
        let dim = self.scale as f32;
        let mut area_mean = 0.0f32;
        let mut index = 0;
        while index < self.anchors.len() {
            let anchor = &self.anchors[index];
            let width = anchor.right - anchor.left;
            let height = anchor.bottom - anchor.top;
            let area = width * height;
            let portion = dim / area.sqrt();
            let mut keep = portion > 9.0 && portion < 30.0;
            if width > height {
                if width / height > 1.2 {
                    keep = false;
                }
            } else if height / width > 1.2 {
                keep = false;
            }
            if keep {
                area_mean += portion;
                index += 1;
            } else {
                self.anchors.remove(index);
            }
        }
        if self.anchors.is_empty() {
            return;
        }

        area_mean /= self.anchors.len() as f32;
        let mut index = 0;
        while index < self.anchors.len() {
            let anchor = &self.anchors[index];
            let area = (anchor.right - anchor.left) * (anchor.bottom - anchor.top);
            let portion = dim / area.sqrt();
            if (portion - area_mean).abs() / area_mean > 0.5 {
                self.anchors.remove(index);
            } else {
                index += 1;
            }
        }
        if self.anchors.is_empty() {
            return;
        }

        self.anchors
            .sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    }

    /// `EReaderScanConnectAnchors`.
    pub fn connect_anchors(&mut self) {
        let scale = self.scale as f32;
        for index in 0..self.anchors.len() {
            let (x, y) = {
                let anchor = &self.anchors[index];
                (anchor.x, anchor.y)
            };
            let mut closest = scale * 2.0;
            let mut threshold = 1.25f32 * closest;
            for (candidate_index, candidate) in self.anchors.iter().enumerate() {
                if index == candidate_index {
                    continue;
                }
                let dx = x - candidate.x;
                let dy = y - candidate.y;
                let distance = dx.hypot(dy);
                if distance < closest {
                    closest = distance;
                    threshold = 1.25f32 * closest;
                }
            }
            if closest >= scale {
                self.anchors[index].neighbors.clear();
                continue;
            }
            let mut neighbors = Vec::new();
            for (candidate_index, candidate) in self.anchors.iter().enumerate() {
                if index == candidate_index {
                    continue;
                }
                let dx = x - candidate.x;
                let dy = y - candidate.y;
                if dx.hypot(dy) <= threshold {
                    neighbors.push(candidate_index);
                }
            }
            self.anchors[index].neighbors = neighbors;
        }
    }

    /// `EReaderScanCreateBlocks`: find the triangles of connected anchors, sample each block and
    /// build its threshold histogram.
    pub fn create_blocks(&mut self) {
        let mut index = 0;
        while index < self.anchors.len() {
            if self.anchors[index].neighbors.len() < 2 {
                index += 1;
                continue;
            }
            let first_neighbor = self.anchors[index].neighbors[0];
            let second_neighbor = self.anchors[index].neighbors[1];
            if let Some(position) = self.anchors[first_neighbor]
                .neighbors
                .iter()
                .position(|&neighbor| neighbor == index)
            {
                self.anchors[first_neighbor].neighbors.remove(position);
            }
            if let Some(position) = self.anchors[second_neighbor]
                .neighbors
                .iter()
                .position(|&neighbor| neighbor == index)
            {
                self.anchors[second_neighbor].neighbors.remove(position);
            }

            let mut left = first_neighbor;
            let mut right = second_neighbor;
            if (self.anchors[left].x - self.anchors[right].x).abs() < 6.0 {
                std::mem::swap(&mut left, &mut right);
            }
            let mut third = None;
            'search: for candidate in &self.anchors[left].neighbors {
                if self.anchors[right].neighbors.contains(candidate) {
                    third = Some(*candidate);
                    break 'search;
                }
            }
            let Some(third) = third else {
                index += 1;
                continue;
            };

            let mut block = Block {
                x: [
                    self.anchors[index].x,
                    self.anchors[left].x,
                    self.anchors[right].x,
                    self.anchors[third].x,
                ],
                y: [
                    self.anchors[index].y,
                    self.anchors[left].y,
                    self.anchors[right].y,
                    self.anchors[third].y,
                ],
                min: self.min,
                max: self.max,
                threshold: self.mean,
                ..Block::default()
            };

            let width = self.width as usize;
            let buffer = &self.buffer;
            for y in 0..BLOCK_DOTS {
                for x in 0..BLOCK_DOTS {
                    let top_x = (block.x[1] - block.x[0]) * x as f32 / 35.0 + block.x[0];
                    let top_y = (block.y[1] - block.y[0]) * x as f32 / 35.0 + block.y[0];
                    let bottom_x = (block.x[3] - block.x[2]) * x as f32 / 35.0 + block.x[2];
                    let bottom_y = (block.y[3] - block.y[2]) * x as f32 / 35.0 + block.y[2];
                    let mid_x = (bottom_x - top_x) * y as f32 / 35.0 + top_x;
                    let mid_y = (bottom_y - top_y) * y as f32 / 35.0 + top_y;
                    let sample = mid_y as usize * width + mid_x as usize;
                    let color = buffer.get(sample).copied().unwrap_or(0);
                    block.raw_dots[y * BLOCK_DOTS + x] = color;
                    if (5..=30).contains(&x) || (5..=30).contains(&y) {
                        block.histogram[usize::from(color)] += 1;
                    }
                }
            }
            self.blocks.push(block);
            index += 1;
        }
    }

    /// `EReaderScanDetectBlockThreshold`.
    pub fn detect_block_threshold(&mut self, block_id: usize) {
        let Some(block) = self.blocks.get(block_id) else {
            return;
        };
        let mut histograms = [0u32; 0xF8];
        for (index, &baseline) in block.histogram.iter().enumerate() {
            histograms[index >> 1] += baseline;
            histograms[0x80 + (index >> 2)] += baseline;
            histograms[0xC0 + (index >> 3)] += baseline;
            histograms[0xE0 + (index >> 4)] += baseline;
            histograms[0xF0 + (index >> 5)] += baseline;
        }
        let coarse = |level: usize, offset: usize| -> u32 {
            match level {
                0 => block.histogram.get(offset).copied().unwrap_or(0),
                1 => histograms.get(offset).copied().unwrap_or(0),
                2 => histograms.get(0x80 + offset).copied().unwrap_or(0),
                3 => histograms.get(0xC0 + offset).copied().unwrap_or(0),
                4 => histograms.get(0xE0 + offset).copied().unwrap_or(0),
                _ => histograms.get(0xF0 + offset).copied().unwrap_or(0),
            }
        };

        let mut offset = 0;
        while offset < 7 {
            if coarse(5, offset) > coarse(5, offset + 1) {
                break;
            }
            offset += 1;
        }
        while offset < 7 {
            if coarse(5, offset) < coarse(5, offset + 1) {
                break;
            }
            offset += 1;
        }
        for level in (0..6).rev() {
            if coarse(level, offset) > coarse(level, offset + 1) {
                offset += 1;
            }
            offset *= 2;
        }
        self.blocks[block_id].threshold = (offset / 2) as u8;
    }

    /// `EReaderScanRecalibrateBlock`.
    pub fn recalibrate_block(&mut self, block_id: usize) -> bool {
        let Some(block) = self.blocks.get_mut(block_id) else {
            return false;
        };
        if block.missing != 0 && block.extra != 0 {
            return false;
        }
        let mut errors = block.errors;
        if block.missing == 0 {
            return false;
        }
        while errors > 0 {
            errors = errors.wrapping_sub(block.histogram[usize::from(block.threshold)]);
            while block.histogram[usize::from(block.threshold)] == 0 && block.threshold < 254 {
                block.threshold += 1;
            }
            block.threshold = block.threshold.wrapping_add(1);
            if block.threshold == 255 {
                return false;
            }
        }
        true
    }

    /// `EReaderScanScanBlock`: classify the block's dots, check its alignment marks, recover its
    /// orientation and store the corrected dots plus the block's address.
    pub fn scan_block(&mut self, block_id: usize, strict: bool) -> bool {
        let Some(block) = self.blocks.get_mut(block_id) else {
            return false;
        };
        block.errors = 0;
        block.missing = 0;
        block.extra = 0;

        let mut dots = [false; BLOCK_DOTS * BLOCK_DOTS];
        for y in 0..BLOCK_DOTS {
            for x in 0..BLOCK_DOTS {
                if !(5..=30).contains(&x) && !(5..=30).contains(&y) {
                    continue;
                }
                dots[y * BLOCK_DOTS + x] = block.raw_dots[y * BLOCK_DOTS + x] < block.threshold;
            }
        }

        let mut horizontal = 0u32;
        let mut vertical = 0u32;
        let mut h_missing = 0u32;
        let mut h_extra = 0u32;
        let mut v_missing = 0u32;
        let mut v_extra = 0u32;
        for i in 3..33 {
            if dots[i] != ALIGNMENT[i] {
                horizontal += 1;
                if ALIGNMENT[i] {
                    h_missing += 1;
                } else {
                    h_extra += 1;
                }
            }
            if dots[i + BLOCK_DOTS * 35] != ALIGNMENT[i] {
                horizontal += 1;
                if ALIGNMENT[i] {
                    h_missing += 1;
                } else {
                    h_extra += 1;
                }
            }
            if dots[i * BLOCK_DOTS] != ALIGNMENT[i] {
                vertical += 1;
                if ALIGNMENT[i] {
                    v_missing += 1;
                } else {
                    v_extra += 1;
                }
            }
            if dots[i * BLOCK_DOTS + 35] != ALIGNMENT[i] {
                vertical += 1;
                if ALIGNMENT[i] {
                    v_missing += 1;
                } else {
                    v_extra += 1;
                }
            }
        }

        let errors;
        if horizontal < vertical {
            errors = horizontal;
            block.errors += horizontal;
            block.extra += h_extra;
            block.missing += h_missing;
            horizontal = 0;
        } else {
            errors = vertical;
            block.errors += vertical;
            block.extra += v_extra;
            block.missing += v_missing;
            vertical = 0;
        }
        if strict && errors != 0 {
            return false;
        }

        let mut sector = [0i32; 2];
        if vertical == 0 {
            for i in 5..30 {
                sector[0] |= i32::from(dots[i]) << (29 - i);
                sector[1] |= i32::from(dots[i + BLOCK_DOTS * 35]) << (29 - i);
            }
        } else {
            for i in 5..30 {
                sector[0] |= i32::from(dots[i * BLOCK_DOTS]) << (29 - i);
                sector[1] |= i32::from(dots[i * BLOCK_DOTS + 35]) << (29 - i);
            }
        }

        let mut x_flip = 1i32;
        let mut y_flip = 1i32;
        let mut x_bias = 0i32;
        let mut y_bias = 0i32;
        block.h_flip = false;
        block.v_flip = false;
        if sector[0] & 0x1FF == 1 {
            y_flip = -1;
            y_bias = 35;
            block.v_flip = true;
            let mut first = 0i32;
            let mut second = 0i32;
            for i in 0..16 {
                first |= ((sector[0] >> (i + 9)) & 1) << (15 - i);
                second |= ((sector[1] >> (i + 9)) & 1) << (15 - i);
            }
            sector[0] = first;
            sector[1] = second;
        }
        sector[0] &= 0xFFFF;
        sector[1] &= 0xFFFF;
        if sector[1] < sector[0] {
            x_flip = -1;
            x_bias = 35;
            block.h_flip = true;
            sector.swap(0, 1);
        }

        block.dots = [false; BLOCK_DOTS * BLOCK_DOTS];
        if horizontal == 0 {
            block.id = sector[0] as u16;
            block.next = sector[1] as u16;
            for y in 0..BLOCK_DOTS {
                let target_y = y as i32 * y_flip + y_bias;
                for x in 0..BLOCK_DOTS {
                    let target_x = x as i32 * x_flip + x_bias;
                    block.dots[target_y as usize * BLOCK_DOTS + target_x as usize] =
                        dots[y * BLOCK_DOTS + x];
                }
            }
        } else {
            block.id = sector[0] as u16;
            block.next = sector[1] as u16;
            for y in 0..BLOCK_DOTS {
                let target_x = y as i32 * x_flip + x_bias;
                for x in 0..BLOCK_DOTS {
                    let target_y = x as i32 * y_flip + y_bias;
                    block.dots[target_y as usize * BLOCK_DOTS + target_x as usize] =
                        dots[y * BLOCK_DOTS + x];
                }
            }
        }
        true
    }

    /// `EReaderScanCard`: run the detection pipeline and decode every block.
    ///
    /// Returns `false` when the anchor or block count is impossible, or when the block
    /// recalibration gives up, exactly like the C function.
    pub fn scan_card(&mut self) -> bool {
        self.detect_params();
        self.anchors.clear();
        self.blocks.clear();
        self.detect_anchors();
        self.filter_anchors();
        if !self.anchors.len().is_multiple_of(2) || self.anchors.len() < 36 {
            return false;
        }
        self.connect_anchors();
        self.create_blocks();
        let blocks = self.blocks.len();
        if blocks == 0 {
            return false;
        }

        for index in 0..blocks {
            self.detect_block_threshold(index);
            let mut errors = (BLOCK_DOTS * BLOCK_DOTS) as u32;
            while !self.scan_block(index, false) {
                if errors < self.blocks[index].errors {
                    return false;
                }
                errors = self.blocks[index].errors;
                if !self.recalibrate_block(index) {
                    return false;
                }
            }
        }
        self.blocks.sort_unstable_by_key(|block| block.id);
        true
    }

    /// The detected anchors, in the C `qsort(_compareAnchors)` order.
    #[must_use]
    pub fn anchors(&self) -> &[Anchor] {
        &self.anchors
    }

    /// The decoded blocks, sorted by [`Block::id`] after a successful [`Scan::scan_card`].
    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The scan's decoded raw blocks without writing a file: `EReaderScanSaveRaw`'s bytes.
    ///
    /// In strict mode an unreadable nibble aborts the decode and `None` is returned; otherwise
    /// the C function substitutes `0xF`, which this port preserves.
    #[must_use]
    pub fn raw_card(&self, strict: bool) -> Option<Vec<u8>> {
        if self.blocks.is_empty() {
            return None;
        }
        let mut data = vec![0u8; BLOCK_BYTES * self.blocks.len()];
        for (block_index, block) in self.blocks.iter().enumerate() {
            let mut bits = [false; BLOCK_BITS];
            let mut offset = 0;
            for y in 2..34 {
                for x in 1..35 {
                    if !(5..=30).contains(&x) && !(5..=30).contains(&y) {
                        continue;
                    }
                    bits[offset] = block.dots[y * BLOCK_DOTS + x];
                    offset += 1;
                }
            }
            for y in 0..BLOCK_BYTES {
                let hi = nibble(&bits, y * 10);
                let lo = nibble(&bits, y * 10 + 5);
                let hi = if hi < 0 {
                    if strict {
                        return None;
                    }
                    0xF
                } else {
                    hi as u8
                };
                let lo = if lo < 0 {
                    if strict {
                        return None;
                    }
                    0xF
                } else {
                    lo as u8
                };
                data[block_index * BLOCK_BYTES + y] = (hi << 4) | lo;
            }
        }
        Some(data)
    }

    /// `EReaderScanSaveRaw`: writes [`Scan::raw_card`] to `path`.
    ///
    /// Returns `false` when there are no blocks or, in strict mode, when a dot group is
    /// unreadable; an I/O failure is an error.
    pub fn save_raw(&self, path: impl AsRef<Path>, strict: bool) -> std::io::Result<bool> {
        let Some(data) = self.raw_card(strict) else {
            return Ok(false);
        };
        std::fs::write(path, data)?;
        Ok(true)
    }

    /// `EReaderScanOutputBitmap`: the decoded blocks as a 1-bit, 44-row bitmap.
    ///
    /// The first `blocks * 35 + 8` bit columns are used; `stride` is the byte width of every
    /// row. Rows start white and dots clear bits, as in the C original.
    ///
    /// # Panics
    ///
    /// Panics when `stride` is too small for the block count.
    #[must_use]
    pub fn output_bitmap(&self, stride: usize) -> Vec<u8> {
        let blocks = self.blocks.len();
        let needed = (blocks * 35 + 5).div_ceil(8).max(1);
        assert!(stride >= needed, "bitmap stride is too small");
        let mut rows = vec![0xFFu8; stride * 44];
        for y in 0..BLOCK_DOTS {
            let line = &mut rows[(y + 4) * stride..(y + 5) * stride];
            let mut offset = 4;
            for (block_index, block) in self.blocks.iter().enumerate() {
                for x in 0..35 {
                    let dot = block.dots[y * BLOCK_DOTS + x];
                    line[offset >> 3] &= !((dot as u8) << ((!offset) & 7));
                    offset += 1;
                }
                if block_index + 1 == blocks {
                    let dot = block.dots[y * BLOCK_DOTS + 35];
                    line[offset >> 3] &= !((dot as u8) << ((!offset) & 7));
                }
            }
        }
        for index in 0..=blocks {
            let offset = index * 35 + 2;
            bit_anchor(&mut rows[stride * 2..], stride, offset);
            bit_anchor(&mut rows[stride * 37..], stride, offset);
        }
        rows
    }
}

fn nibble(bits: &[bool; BLOCK_BITS], offset: usize) -> i8 {
    let mut value = 0usize;
    for bit in 0..5 {
        if bits[offset + bit] {
            value |= 1 << (4 - bit);
        }
    }
    NYBBLE_LOOKUP[value]
}

fn bit_anchor(output: &mut [u8], stride: usize, offset: usize) {
    const ANCHOR: [[u8; 5]; 5] = [
        [0, 1, 1, 1, 0],
        [1, 1, 1, 1, 1],
        [1, 1, 1, 1, 1],
        [1, 1, 1, 1, 1],
        [0, 1, 1, 1, 0],
    ];
    for y in 0..5 {
        let line = &mut output[y * stride..(y + 1) * stride];
        for (x, pattern) in ANCHOR[y].iter().enumerate() {
            let target = x + offset;
            let shift = (!target) & 7;
            line[target >> 3] |= 1 << shift;
            line[target >> 3] &= !(pattern << shift);
        }
    }
}

/// `ConvolutionKernelFillRadial` with `rank == 2` and equal dimensions, then the packed-8
/// convolution. The kernel is a normalised radial hat.
fn radial_kernel(dim: usize) -> Vec<f32> {
    let dim = dim.max(1);
    let support =
        12.0f32 / (std::f32::consts::PI * (dim - 1).max(1) as f32 * (dim - 1).max(1) as f32);
    let radius = (dim - 1) as f32 / 2.0;
    let mut kernel = vec![0.0f32; dim * dim];
    for y in 0..dim {
        for x in 0..dim {
            let r = (1.0 - ((x as f32 - radius) / radius).hypot((y as f32 - radius) / radius))
                * support;
            kernel[y * dim + x] = r.max(0.0);
        }
    }
    kernel
}

fn convolve_clamped(
    source: &[u8],
    width: usize,
    height: usize,
    kernel: &[f32],
    kernel_width: usize,
    kernel_height: usize,
) -> Vec<u8> {
    let centre_x = kernel_width / 2;
    let centre_y = kernel_height / 2;
    let mut output = vec![0u8; width * height];
    for y in 0..height {
        for x in 0..width {
            let mut sum = 0.0f32;
            for ky in 0..kernel_height {
                let mut cy = 0;
                if y + ky > centre_y {
                    cy = y + ky - centre_y;
                }
                if cy >= height {
                    cy = height - 1;
                }
                let row = &source[cy * width..cy * width + width];
                for kx in 0..kernel_width {
                    let mut cx = 0;
                    if x + kx > centre_x {
                        cx = x + kx - centre_x;
                    }
                    if cx >= width {
                        cx = width - 1;
                    }
                    sum += f32::from(row[cx]) * kernel[ky * kernel_width + kx];
                }
            }
            output[y * width + x] = sum as u8;
        }
    }
    output
}

fn resample_gray(
    source: &[u8],
    src_width: u32,
    src_height: u32,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let mut output = vec![0u8; width as usize * height as usize];
    if src_width == 0 || src_height == 0 || width == 0 || height == 0 {
        return output;
    }
    let src_width = src_width as usize;
    let src_height = src_height as usize;
    let width = width as usize;
    let height = height as usize;
    for y in 0..height {
        let source_y = ((y as f32 + 0.5) * src_height as f32 / height as f32 - 0.5).max(0.0);
        let y0 = (source_y.floor() as usize).min(src_height - 1);
        let y1 = (y0 + 1).min(src_height - 1);
        let ty = source_y - y0 as f32;
        for x in 0..width {
            let source_x = ((x as f32 + 0.5) * src_width as f32 / width as f32 - 0.5).max(0.0);
            let x0 = (source_x.floor() as usize).min(src_width - 1);
            let x1 = (x0 + 1).min(src_width - 1);
            let tx = source_x - x0 as f32;
            let top = f32::from(source[y0 * src_width + x0]);
            let top_right = f32::from(source[y0 * src_width + x1]);
            let bottom = f32::from(source[y1 * src_width + x0]);
            let bottom_right = f32::from(source[y1 * src_width + x1]);
            let upper = top + (top_right - top) * tx;
            let lower = bottom + (bottom_right - bottom) * tx;
            output[y * width + x] = (upper + (lower - upper) * ty) as u8;
        }
    }
    output
}
