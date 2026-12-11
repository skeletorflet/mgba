//! The video backend helpers from `src/feature/video-backend.c`: frame extent calculation and
//! layer recentering.
//!
//! The C unit works on `struct VideoBackend`, whose layer geometry lives behind the
//! `layerDimensions`/`setLayerDimensions`/`imageSize` function pointers. Here those pointers
//! are [`VideoBackend`] trait methods, and the geometry type is [`Rectangle`] (`struct
//! mRectangle`).

use std::ffi::c_void;

/// `WHandle`: `HWND` on Windows, an opaque pointer elsewhere.
pub type WHandle = *mut c_void;

/// `enum VideoLayer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum VideoLayer {
    /// `VIDEO_LAYER_BACKGROUND`.
    Background = 0,
    /// `VIDEO_LAYER_BEZEL`.
    Bezel = 1,
    /// `VIDEO_LAYER_IMAGE`.
    Image = 2,
    /// `VIDEO_LAYER_OVERLAY0`.
    Overlay0 = 3,
    /// `VIDEO_LAYER_OVERLAY1`.
    Overlay1 = 4,
    /// `VIDEO_LAYER_OVERLAY2`.
    Overlay2 = 5,
    /// `VIDEO_LAYER_OVERLAY3`.
    Overlay3 = 6,
    /// `VIDEO_LAYER_OVERLAY4`.
    Overlay4 = 7,
    /// `VIDEO_LAYER_OVERLAY5`.
    Overlay5 = 8,
    /// `VIDEO_LAYER_OVERLAY6`.
    Overlay6 = 9,
    /// `VIDEO_LAYER_OVERLAY7`.
    Overlay7 = 10,
    /// `VIDEO_LAYER_OVERLAY8`.
    Overlay8 = 11,
    /// `VIDEO_LAYER_OVERLAY9`.
    Overlay9 = 12,
    /// `VIDEO_LAYER_MAX`.
    Max = 13,
}

impl VideoLayer {
    /// The raw enumerator value.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `VIDEO_LAYER_OVERLAY_COUNT`.
pub const VIDEO_LAYER_OVERLAY_COUNT: usize =
    VideoLayer::Max as usize - VideoLayer::Overlay0 as usize;

/// `struct mRectangle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rectangle {
    /// `x`.
    pub x: i32,
    /// `y`.
    pub y: i32,
    /// `width`.
    pub width: i32,
    /// `height`.
    pub height: i32,
}

impl Rectangle {
    /// `mRectangleUnion`.
    pub fn union(&mut self, add: &Self) {
        let mut x0 = self.x;
        let mut y0 = self.y;
        let mut x1 = self.x + self.width;
        let mut y1 = self.y + self.height;

        if add.x < x0 {
            x0 = add.x;
        }
        if add.y < y0 {
            y0 = add.y;
        }
        if add.x + add.width > x1 {
            x1 = add.x + add.width;
        }
        if add.y + add.height > y1 {
            y1 = add.y + add.height;
        }

        self.x = x0;
        self.y = y0;
        self.width = x1 - x0;
        self.height = y1 - y0;
    }

    /// `mRectangleCenter`.
    pub fn center(&self, rect: &mut Self) {
        rect.x = self.x + (self.width - rect.width) / 2;
        rect.y = self.y + (self.height - rect.height) / 2;
    }
}

/// The `struct VideoBackend` virtual table.
///
/// The C struct also carries presentation options (`filter`, `lockAspectRatio`,
/// `lockIntegerScaling`, `interframeBlending`, `cropToLayer`) and a `user` pointer; none of
/// them are read by `video-backend.c`, so they stay with the implementor.
pub trait VideoBackend {
    /// `init`.
    fn init(&mut self, _handle: WHandle) {}
    /// `deinit`.
    fn deinit(&mut self) {}
    /// `setLayerDimensions`.
    fn set_layer_dimensions(&mut self, _layer: VideoLayer, _dims: &Rectangle) {}
    /// `layerDimensions`.
    fn layer_dimensions(&self, _layer: VideoLayer, dims: &mut Rectangle) {
        *dims = Rectangle::default();
    }
    /// `swap`.
    fn swap(&mut self) {}
    /// `clear`.
    fn clear(&mut self) {}
    /// `contextResized`.
    fn context_resized(&mut self, _width: u32, _height: u32, _max_width: u32, _max_height: u32) {}
    /// `setImageSize`.
    fn set_image_size(&mut self, _layer: VideoLayer, _width: i32, _height: i32) {}
    /// `imageSize`.
    fn image_size(&self, _layer: VideoLayer, width: &mut i32, height: &mut i32) {
        *width = 0;
        *height = 0;
    }
    /// `setImage`.
    fn set_image(&mut self, _layer: VideoLayer, _frame: *const c_void) {}
    /// `drawFrame`.
    fn draw_frame(&mut self) {}
}

/// `VideoBackendGetFrame`.
#[must_use]
pub fn get_frame(backend: &dyn VideoBackend) -> Rectangle {
    let mut frame = Rectangle::default();
    for raw in 0..VideoLayer::Max.raw() {
        let layer = layer_from_raw(raw).expect("every layer below Max is defined");
        let mut dims = Rectangle::default();
        backend.layer_dimensions(layer, &mut dims);
        frame.union(&dims);
    }
    frame
}

/// `VideoBackendGetFrameSize`.
#[must_use]
pub fn get_frame_size(backend: &dyn VideoBackend) -> (u32, u32) {
    let frame = get_frame(backend);
    (frame.width as u32, frame.height as u32)
}

/// `VideoBackendRecenter`.
///
/// Only `VIDEO_LAYER_BACKGROUND` is centered, as in the C `centeredLayers` table. A `scale`
/// of zero means one.
pub fn recenter(backend: &mut dyn VideoBackend, scale: u32) {
    let mut frame = Rectangle::default();
    backend.image_size(VideoLayer::Image, &mut frame.width, &mut frame.height);
    let scale = if scale == 0 { 1 } else { scale };

    let mut width = 0;
    let mut height = 0;
    backend.image_size(VideoLayer::Background, &mut width, &mut height);
    let mut dims = Rectangle {
        width: width.wrapping_mul(scale as i32),
        height: height.wrapping_mul(scale as i32),
        ..Rectangle::default()
    };
    frame.center(&mut dims);
    backend.set_layer_dimensions(VideoLayer::Background, &dims);
}

fn layer_from_raw(raw: u32) -> Option<VideoLayer> {
    Some(match raw {
        0 => VideoLayer::Background,
        1 => VideoLayer::Bezel,
        2 => VideoLayer::Image,
        3 => VideoLayer::Overlay0,
        4 => VideoLayer::Overlay1,
        5 => VideoLayer::Overlay2,
        6 => VideoLayer::Overlay3,
        7 => VideoLayer::Overlay4,
        8 => VideoLayer::Overlay5,
        9 => VideoLayer::Overlay6,
        10 => VideoLayer::Overlay7,
        11 => VideoLayer::Overlay8,
        12 => VideoLayer::Overlay9,
        _ => return None,
    })
}
