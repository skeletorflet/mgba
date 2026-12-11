//! The video backend command proxy from `src/feature/proxy-backend.c`.
//!
//! [`ProxyBackend`] owns the real backend on one thread; [`ProxyHandle`] is the producer-side
//! [`VideoBackend`] implementation. Each trait call is encoded into the same 32-byte command
//! layout the C `struct mVideoBackendCommand` has on x86_64 (a 4-byte type, the 8-byte
//! handle/layer union and the 16-byte data union) and pushed through a [`RingFifo`] sized like
//! the C `0x80`-slot queues. Blocking commands (`init`, `deinit`, `layerDimensions`, `swap`,
//! `imageSize`, `setImage`) wait for a reply before returning; the others return as soon as the
//! command is queued.
//!
//! The Rust port keeps raw window/image handles opaque: [`VideoBackend`] carries the pointer
//! types, and the command queue stores their addresses. Nothing dereferences them.

use std::ffi::c_void;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use feature_video_log::{Rectangle, VideoBackend, VideoLayer, WHandle};
use mgba_util::ring_fifo::RingFifo;

use crate::Wakeup;

/// `RingFIFOInit(&proxy->in, sizeof(union mVideoBackendCommandData) * 0x80)`.
pub const COMMAND_QUEUE_BYTES: usize = 0x80 * 16;
/// The reply queue uses the same size; each reply is one 16-byte data union.
pub const REPLY_QUEUE_BYTES: usize = COMMAND_QUEUE_BYTES;

/// `sizeof(struct mVideoBackendCommand)` on x86_64: type, handle/layer union, data union.
const COMMAND_SIZE: usize = 32;
/// `sizeof(union mVideoBackendCommandData)`.
const REPLY_SIZE: usize = 16;

/// `enum mVideoBackendCommandType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum CommandType {
    /// `mVB_CMD_DUMMY`.
    Dummy = 0,
    /// `mVB_CMD_INIT`.
    Init = 1,
    /// `mVB_CMD_DEINIT`.
    Deinit = 2,
    /// `mVB_CMD_SET_LAYER_DIMENSIONS`.
    SetLayerDimensions = 3,
    /// `mVB_CMD_LAYER_DIMENSIONS`.
    LayerDimensions = 4,
    /// `mVB_CMD_SWAP`.
    Swap = 5,
    /// `mVB_CMD_CLEAR`.
    Clear = 6,
    /// `mVB_CMD_CONTEXT_RESIZED`.
    ContextResized = 7,
    /// `mVB_CMD_SET_IMAGE_SIZE`.
    SetImageSize = 8,
    /// `mVB_CMD_IMAGE_SIZE`.
    ImageSize = 9,
    /// `mVB_CMD_SET_IMAGE`.
    SetImage = 10,
    /// `mVB_CMD_DRAW_FRAME`.
    DrawFrame = 11,
}

impl CommandType {
    /// The raw enumerator value.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self as u32
    }

    /// Decodes a raw enumerator value.
    #[must_use]
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Dummy,
            1 => Self::Init,
            2 => Self::Deinit,
            3 => Self::SetLayerDimensions,
            4 => Self::LayerDimensions,
            5 => Self::Swap,
            6 => Self::Clear,
            7 => Self::ContextResized,
            8 => Self::SetImageSize,
            9 => Self::ImageSize,
            10 => Self::SetImage,
            11 => Self::DrawFrame,
            _ => return None,
        })
    }

    /// `mVideoProxyBackendCommandIsBlocking` for a valid enumerator.
    #[must_use]
    pub const fn is_blocking(self) -> bool {
        matches!(
            self,
            Self::Init
                | Self::Deinit
                | Self::LayerDimensions
                | Self::Swap
                | Self::ImageSize
                | Self::SetImage
        )
    }
}

/// `mVideoProxyBackendCommandIsBlocking`: unknown commands take the C `default:` branch.
#[must_use]
pub fn command_is_blocking(raw: u32) -> bool {
    CommandType::from_raw(raw).is_none_or(CommandType::is_blocking)
}

/// One queued `struct mVideoBackendCommand`.
#[derive(Clone, Copy, Debug)]
enum Command {
    Dummy,
    Init(usize),
    Deinit,
    SetLayerDimensions(VideoLayer, Rectangle),
    LayerDimensions(VideoLayer),
    Swap,
    Clear,
    ContextResized {
        width: u32,
        height: u32,
        max_width: u32,
        max_height: u32,
    },
    SetImageSize(VideoLayer, i32, i32),
    ImageSize(VideoLayer),
    SetImage(VideoLayer, usize),
    DrawFrame,
}

impl Command {
    const fn kind(self) -> CommandType {
        match self {
            Self::Dummy => CommandType::Dummy,
            Self::Init(_) => CommandType::Init,
            Self::Deinit => CommandType::Deinit,
            Self::SetLayerDimensions(..) => CommandType::SetLayerDimensions,
            Self::LayerDimensions(_) => CommandType::LayerDimensions,
            Self::Swap => CommandType::Swap,
            Self::Clear => CommandType::Clear,
            Self::ContextResized { .. } => CommandType::ContextResized,
            Self::SetImageSize(..) => CommandType::SetImageSize,
            Self::ImageSize(_) => CommandType::ImageSize,
            Self::SetImage(..) => CommandType::SetImage,
            Self::DrawFrame => CommandType::DrawFrame,
        }
    }

    const fn is_blocking(self) -> bool {
        self.kind().is_blocking()
    }

    /// Lays the command out like the C struct: type at 0, handle/layer union at 8, data at 16.
    fn encode(self) -> [u8; COMMAND_SIZE] {
        let mut bytes = [0u8; COMMAND_SIZE];
        bytes[0..4].copy_from_slice(&self.kind().raw().to_le_bytes());
        match self {
            Self::Dummy | Self::Deinit | Self::Swap | Self::Clear | Self::DrawFrame => {}
            Self::Init(handle) => {
                bytes[8..16].copy_from_slice(&(handle as u64).to_le_bytes());
            }
            Self::SetImage(layer, handle) => {
                bytes[8..12].copy_from_slice(&layer.raw().to_le_bytes());
                bytes[16..24].copy_from_slice(&(handle as u64).to_le_bytes());
            }
            Self::SetLayerDimensions(layer, dims) => {
                bytes[8..12].copy_from_slice(&layer.raw().to_le_bytes());
                bytes[16..20].copy_from_slice(&dims.x.to_le_bytes());
                bytes[20..24].copy_from_slice(&dims.y.to_le_bytes());
                bytes[24..28].copy_from_slice(&dims.width.to_le_bytes());
                bytes[28..32].copy_from_slice(&dims.height.to_le_bytes());
            }
            Self::LayerDimensions(layer) | Self::ImageSize(layer) => {
                bytes[8..12].copy_from_slice(&layer.raw().to_le_bytes());
            }
            Self::SetImageSize(layer, width, height) => {
                bytes[8..12].copy_from_slice(&layer.raw().to_le_bytes());
                bytes[16..20].copy_from_slice(&width.to_le_bytes());
                bytes[20..24].copy_from_slice(&height.to_le_bytes());
            }
            Self::ContextResized {
                width,
                height,
                max_width,
                max_height,
            } => {
                bytes[16..20].copy_from_slice(&width.to_le_bytes());
                bytes[20..24].copy_from_slice(&height.to_le_bytes());
                bytes[24..28].copy_from_slice(&max_width.to_le_bytes());
                bytes[28..32].copy_from_slice(&max_height.to_le_bytes());
            }
        }
        bytes
    }

    /// Inverse of [`Command::encode`]; only encoded commands are ever decoded.
    fn decode(bytes: &[u8; COMMAND_SIZE]) -> Self {
        let raw = u32::from_le_bytes(bytes[0..4].try_into().expect("4 bytes"));
        let kind = CommandType::from_raw(raw).expect("queued commands have a valid type");
        let layer = || {
            let raw = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes"));
            layer_from_raw(raw).expect("queued commands have a valid layer")
        };
        let word = |range: std::ops::Range<usize>| {
            i32::from_le_bytes(bytes[range].try_into().expect("4 bytes"))
        };
        let handle = |range: std::ops::Range<usize>| {
            u64::from_le_bytes(bytes[range].try_into().expect("8 bytes")) as usize
        };
        match kind {
            CommandType::Dummy => Self::Dummy,
            CommandType::Init => Self::Init(handle(8..16)),
            CommandType::Deinit => Self::Deinit,
            CommandType::SetLayerDimensions => Self::SetLayerDimensions(
                layer(),
                Rectangle {
                    x: word(16..20),
                    y: word(20..24),
                    width: word(24..28),
                    height: word(28..32),
                },
            ),
            CommandType::LayerDimensions => Self::LayerDimensions(layer()),
            CommandType::Swap => Self::Swap,
            CommandType::Clear => Self::Clear,
            CommandType::ContextResized => Self::ContextResized {
                width: u32::from_le_bytes(bytes[16..20].try_into().expect("4 bytes")),
                height: u32::from_le_bytes(bytes[20..24].try_into().expect("4 bytes")),
                max_width: u32::from_le_bytes(bytes[24..28].try_into().expect("4 bytes")),
                max_height: u32::from_le_bytes(bytes[28..32].try_into().expect("4 bytes")),
            },
            CommandType::SetImageSize => Self::SetImageSize(layer(), word(16..20), word(20..24)),
            CommandType::ImageSize => Self::ImageSize(layer()),
            CommandType::SetImage => Self::SetImage(layer(), handle(16..24)),
            CommandType::DrawFrame => Self::DrawFrame,
        }
    }
}

/// One queued `union mVideoBackendCommandData`.
#[derive(Clone, Copy, Debug, Default)]
enum Reply {
    /// No reply value; only consumes the queue slot.
    #[default]
    Unit,
    /// `out.dims` from `layerDimensions`.
    Dims(Rectangle),
    /// `out.s` from `imageSize`.
    Size { width: i32, height: i32 },
}

impl Reply {
    fn encode(self) -> [u8; REPLY_SIZE] {
        let mut bytes = [0u8; REPLY_SIZE];
        match self {
            Self::Unit => {}
            Self::Dims(dims) => {
                bytes[0..4].copy_from_slice(&dims.x.to_le_bytes());
                bytes[4..8].copy_from_slice(&dims.y.to_le_bytes());
                bytes[8..12].copy_from_slice(&dims.width.to_le_bytes());
                bytes[12..16].copy_from_slice(&dims.height.to_le_bytes());
            }
            Self::Size { width, height } => {
                bytes[0..4].copy_from_slice(&width.to_le_bytes());
                bytes[4..8].copy_from_slice(&height.to_le_bytes());
            }
        }
        bytes
    }

    fn dims(bytes: &[u8; REPLY_SIZE]) -> Self {
        Self::Dims(Rectangle {
            x: i32::from_le_bytes(bytes[0..4].try_into().expect("4 bytes")),
            y: i32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes")),
            width: i32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes")),
            height: i32::from_le_bytes(bytes[12..16].try_into().expect("4 bytes")),
        })
    }

    fn size(bytes: &[u8; REPLY_SIZE]) -> Self {
        Self::Size {
            width: i32::from_le_bytes(bytes[0..4].try_into().expect("4 bytes")),
            height: i32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes")),
        }
    }
}

/// `enum VideoLayer` from a raw value, as `proxy-backend.c` passes it through untouched.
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

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // C mutexes have no poisoning; a panic elsewhere must not turn later queue operations into
    // panics.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wait<'a, T>(cond: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    cond.wait(guard).unwrap_or_else(PoisonError::into_inner)
}

/// The queues, shared by the renderer-side [`ProxyBackend`] and any number of [`ProxyHandle`]s.
struct Shared {
    input: Mutex<RingFifo>,
    in_wait: Condvar,
    output: Mutex<RingFifo>,
    out_wait: Condvar,
    wakeup: Mutex<Option<Wakeup>>,
}

/// `struct mVideoProxyBackend` on the renderer thread: owns the real backend and runs commands.
pub struct ProxyBackend<B> {
    shared: Arc<Shared>,
    backend: Mutex<B>,
}

impl<B: VideoBackend> ProxyBackend<B> {
    /// `mVideoProxyBackendInit`: installs `backend` behind a fresh pair of queues.
    pub fn new(backend: B) -> Self {
        Self {
            shared: Arc::new(Shared {
                input: Mutex::new(RingFifo::new(COMMAND_QUEUE_BYTES)),
                in_wait: Condvar::new(),
                output: Mutex::new(RingFifo::new(REPLY_QUEUE_BYTES)),
                out_wait: Condvar::new(),
                wakeup: Mutex::new(None),
            }),
            backend: Mutex::new(backend),
        }
    }

    /// The producer side handed to the emulation or UI thread.
    #[must_use]
    pub fn handle(&self) -> ProxyHandle {
        ProxyHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// `mVideoProxyBackendRun`: runs at most one queued command.
    ///
    /// With `block` false this returns whether a command was available; with `block` true it
    /// waits for one. The C unit handles a single command per call, and its callers rely on
    /// that (each queued-call notification runs one command).
    pub fn run(&self, block: bool) -> bool {
        let Some(command) = self.read_command(block) else {
            return false;
        };
        let reply = {
            let mut backend = lock(&self.backend);
            dispatch(&mut *backend, command)
        };
        if command.is_blocking() {
            self.write_reply(reply);
        }
        true
    }

    fn read_command(&self, block: bool) -> Option<Command> {
        let mut input = lock(&self.shared.input);
        loop {
            let mut bytes = [0u8; COMMAND_SIZE];
            if input.read(&mut bytes) != 0 {
                self.shared.in_wait.notify_all();
                return Some(Command::decode(&bytes));
            }
            self.shared.in_wait.notify_all();
            if !block {
                return None;
            }
            input = wait(&self.shared.in_wait, input);
        }
    }

    fn write_reply(&self, reply: Reply) {
        let bytes = reply.encode();
        let mut output = lock(&self.shared.output);
        while output.write(&bytes) == 0 {
            output = wait(&self.shared.out_wait, output);
        }
        self.shared.out_wait.notify_all();
    }
}

/// The `VideoBackend` implementation of the C proxy: queues calls for [`ProxyBackend::run`].
#[derive(Clone)]
pub struct ProxyHandle {
    shared: Arc<Shared>,
}

impl ProxyHandle {
    /// Sets `wakeupCb`, called after a command is queued (including non-blocking ones).
    pub fn set_wakeup(&self, wakeup: Option<Wakeup>) {
        *lock(&self.shared.wakeup) = wakeup;
    }

    fn submit(&self, command: Command) -> Reply {
        let bytes = command.encode();
        {
            let mut input = lock(&self.shared.input);
            while input.write(&bytes) == 0 {
                input = wait(&self.shared.in_wait, input);
            }
            // The C producer relies on `wakeupCb`, not on this condvar; notifying here is what
            // makes the intended blocking `run` form work.
            self.shared.in_wait.notify_all();
        }
        let wakeup = lock(&self.shared.wakeup).clone();
        if let Some(wakeup) = wakeup {
            wakeup();
        }
        if !command.is_blocking() {
            return Reply::Unit;
        }
        let mut output = lock(&self.shared.output);
        loop {
            let mut bytes = [0u8; REPLY_SIZE];
            if output.read(&mut bytes) != 0 {
                return match command.kind() {
                    CommandType::LayerDimensions => Reply::dims(&bytes),
                    CommandType::ImageSize => Reply::size(&bytes),
                    _ => Reply::Unit,
                };
            }
            output = wait(&self.shared.out_wait, output);
        }
    }
}

impl VideoBackend for ProxyHandle {
    fn init(&mut self, handle: WHandle) {
        self.submit(Command::Init(handle as usize));
    }

    fn deinit(&mut self) {
        self.submit(Command::Deinit);
    }

    fn set_layer_dimensions(&mut self, layer: VideoLayer, dims: &Rectangle) {
        self.submit(Command::SetLayerDimensions(layer, *dims));
    }

    fn layer_dimensions(&self, layer: VideoLayer, dims: &mut Rectangle) {
        if let Reply::Dims(reply) = self.submit(Command::LayerDimensions(layer)) {
            *dims = reply;
        }
    }

    fn swap(&mut self) {
        self.submit(Command::Swap);
    }

    fn clear(&mut self) {
        self.submit(Command::Clear);
    }

    fn context_resized(&mut self, width: u32, height: u32, max_width: u32, max_height: u32) {
        self.submit(Command::ContextResized {
            width,
            height,
            max_width,
            max_height,
        });
    }

    fn set_image_size(&mut self, layer: VideoLayer, width: i32, height: i32) {
        self.submit(Command::SetImageSize(layer, width, height));
    }

    fn image_size(&self, layer: VideoLayer, width: &mut i32, height: &mut i32) {
        if let Reply::Size {
            width: w,
            height: h,
        } = self.submit(Command::ImageSize(layer))
        {
            *width = w;
            *height = h;
        }
    }

    fn set_image(&mut self, layer: VideoLayer, frame: *const c_void) {
        self.submit(Command::SetImage(layer, frame as usize));
    }

    fn draw_frame(&mut self) {
        self.submit(Command::DrawFrame);
    }
}

/// `mVideoProxyBackendRun`'s switch.
fn dispatch<B: VideoBackend>(backend: &mut B, command: Command) -> Reply {
    match command {
        Command::Dummy => Reply::Unit,
        Command::Init(handle) => {
            backend.init(handle as WHandle);
            Reply::Unit
        }
        Command::Deinit => {
            backend.deinit();
            Reply::Unit
        }
        Command::SetLayerDimensions(layer, dims) => {
            backend.set_layer_dimensions(layer, &dims);
            Reply::Unit
        }
        Command::LayerDimensions(layer) => {
            let mut dims = Rectangle::default();
            backend.layer_dimensions(layer, &mut dims);
            Reply::Dims(dims)
        }
        Command::Swap => {
            backend.swap();
            Reply::Unit
        }
        Command::Clear => {
            backend.clear();
            Reply::Unit
        }
        Command::ContextResized {
            width,
            height,
            max_width,
            max_height,
        } => {
            backend.context_resized(width, height, max_width, max_height);
            Reply::Unit
        }
        Command::SetImageSize(layer, width, height) => {
            backend.set_image_size(layer, width, height);
            Reply::Unit
        }
        Command::ImageSize(layer) => {
            let mut width = 0;
            let mut height = 0;
            backend.image_size(layer, &mut width, &mut height);
            Reply::Size { width, height }
        }
        Command::SetImage(layer, frame) => {
            backend.set_image(layer, frame as *const c_void);
            Reply::Unit
        }
        Command::DrawFrame => {
            backend.draw_frame();
            Reply::Unit
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, CommandType, Reply, command_is_blocking};
    use feature_video_log::{Rectangle, VideoLayer};

    #[test]
    fn every_command_round_trips() {
        let commands = [
            Command::Dummy,
            Command::Init(0x1234_5678_9abc_def0),
            Command::Deinit,
            Command::SetLayerDimensions(
                VideoLayer::Overlay7,
                Rectangle {
                    x: -1,
                    y: -2,
                    width: 3,
                    height: 4,
                },
            ),
            Command::LayerDimensions(VideoLayer::Bezel),
            Command::Swap,
            Command::Clear,
            Command::ContextResized {
                width: 1,
                height: 2,
                max_width: 3,
                max_height: 4,
            },
            Command::SetImageSize(VideoLayer::Image, -5, 6),
            Command::ImageSize(VideoLayer::Overlay9),
            Command::SetImage(VideoLayer::Background, 0xdead_beef),
            Command::DrawFrame,
        ];
        for command in commands {
            let bytes = command.encode();
            let decoded = Command::decode(&bytes);
            assert_eq!(format!("{decoded:?}"), format!("{command:?}"));
        }
    }

    #[test]
    fn replies_round_trip() {
        let dims = Reply::Dims(Rectangle {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        });
        assert!(matches!(
            Reply::dims(&dims.encode()),
            Reply::Dims(Rectangle {
                x: 1,
                y: 2,
                width: 3,
                height: 4
            })
        ));
        let size = Reply::Size {
            width: 7,
            height: 8,
        };
        assert!(matches!(
            Reply::size(&size.encode()),
            Reply::Size {
                width: 7,
                height: 8
            }
        ));
    }

    #[test]
    fn blocking_table_matches_c_default() {
        for raw in 0..=11 {
            let command = CommandType::from_raw(raw).expect("valid type");
            assert_eq!(command_is_blocking(raw), command.is_blocking());
        }
        assert!(command_is_blocking(12));
        assert!(command_is_blocking(u32::MAX));
    }
}
