//! The video log container: `struct mVideoLogContext` and its channels from
//! `src/feature/video-logger.c`.
//!
//! A video log is a sequence of 16-byte little-endian block headers around the payloads
//! produced by [`crate::Logger`]:
//!
//! ```text
//! mVideoLogHeader  { char magic[4] = "mVL\0"; u32 flags; u32 platform; u32 nChannels }
//! mVLBlockHeader   { u32 blockType, u32 length, u32 channelId, u32 flags }
//! ```
//!
//! The file starts with the header, followed by an optional initial-state block
//! (`BLOCK_INITIAL_STATE`, possibly zlib-compressed) and one `BLOCK_CHANNEL_HEADER` per
//! channel. Recorded data then arrives as `BLOCK_DATA` blocks tagged with a channel id, and
//! the stream ends with the `BLOCK_FOOTER` marker. There is no separate version field: a log
//! is identified by its magic and platform and rejected if either does not match.
//!
//! The C context owns a `struct VFile` and an array of 32 channel records; here the backing
//! store is the [`VFile`] trait and the channels are owned inline exactly like the C array.
//! The core side of `mVideoLogContextCreate`, `mVideoLogContextRewind` and the platform
//! lookup in `mVideoLogCoreFind` is the [`Core`] trait.

use std::cell::RefCell;
use std::io::{SeekFrom, Write};
use std::rc::Rc;

use flate2::write::ZlibEncoder;
use flate2::{Compression, Decompress, FlushDecompress, Status};
use mgba_util::circle_buffer::CircleBuffer;
use mgba_util::vfs::{MemoryFile, VFile};

/// `mVL_MAX_CHANNELS`.
pub const MAX_CHANNELS: usize = 32;
/// `mVL_MAGIC`, including its terminating NUL.
pub const MAGIC: [u8; 4] = *b"mVL\0";
/// `BUFFER_BASE_SIZE`: the initial size of each channel's circle buffer.
pub const BUFFER_BASE_SIZE: usize = 0x20000;
/// `MAX_BLOCK_SIZE`: the largest block payload a reader accepts.
pub const MAX_BLOCK_SIZE: usize = 0x800000;

/// `mVL_BLOCK_INITIAL_STATE`.
pub const BLOCK_INITIAL_STATE: u32 = 1;
/// `mVL_BLOCK_CHANNEL_HEADER`.
pub const BLOCK_CHANNEL_HEADER: u32 = 2;
/// `mVL_BLOCK_DATA`.
pub const BLOCK_DATA: u32 = 3;
/// `mVL_BLOCK_FOOTER`.
pub const BLOCK_FOOTER: u32 = 0x784C_566D;

/// `mVL_FLAG_HAS_INITIAL_STATE`.
pub const FLAG_HAS_INITIAL_STATE: u32 = 1;
/// `mVL_FLAG_BLOCK_COMPRESSED`.
pub const FLAG_BLOCK_COMPRESSED: u32 = 1;

/// `enum mPlatform`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// `mPLATFORM_NONE`.
    None,
    /// `mPLATFORM_GBA`.
    Gba,
    /// `mPLATFORM_GB`.
    Gb,
}

impl Platform {
    /// The raw `enum mPlatform` value (`mPLATFORM_NONE` is `-1`).
    #[must_use]
    pub const fn raw(self) -> i32 {
        match self {
            Self::None => -1,
            Self::Gba => 0,
            Self::Gb => 1,
        }
    }

    /// Decodes a raw `enum mPlatform` value.
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            0 => Self::Gba,
            1 => Self::Gb,
            _ => Self::None,
        }
    }
}

/// The core operations the video log context needs.
///
/// `state_size` and `save_state` stand in for the `stateSize` field and
/// `mCoreSaveStateNamed(core, vf, 0)`; `load_state` for `mCoreLoadStateNamed(core, vf, 0)`.
/// The two video-log hooks are the `startVideoLog`/`endVideoLog` entries of `struct mCore`.
///
/// `start_video_log` receives the freshly created context so the core can add its channel and
/// attach its logger, exactly like the GBA/GB core implementations do.
pub trait Core {
    /// `core->platform`.
    fn platform(&self) -> Platform;

    /// `core->stateSize`.
    fn state_size(&self) -> usize;

    /// `mCoreSaveStateNamed(core, vf, 0)`: writes the initial savestate into `vf`.
    fn save_state(&mut self, vf: &mut dyn VFile) -> bool;

    /// `mCoreLoadStateNamed(core, vf, 0)`: restores a savestate from `vf`.
    fn load_state(&mut self, vf: &mut dyn VFile) -> bool;

    /// `core->startVideoLog(core, context)`.
    fn start_video_log(&mut self, context: &mut LogContext);

    /// `core->endVideoLog(core)`.
    fn end_video_log(&mut self);
}

/// `enum mVideoLoggerInjectionPoint`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InjectionPoint {
    /// `LOGGER_INJECTION_IMMEDIATE`.
    Immediate = 0,
    /// `LOGGER_INJECTION_FIRST_SCANLINE`.
    FirstScanline = 1,
}

/// One `mVLBlockHeader`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BlockHeader {
    pub(crate) block_type: u32,
    pub(crate) length: u32,
    pub(crate) channel_id: u32,
    pub(crate) flags: u32,
}

impl BlockHeader {
    pub(crate) fn to_bytes(self) -> [u8; 16] {
        let mut bytes = [0u8; 16];
        bytes[0..4].copy_from_slice(&self.block_type.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.length.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.channel_id.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.flags.to_le_bytes());
        bytes
    }

    pub(crate) fn from_bytes(bytes: &[u8; 16]) -> Self {
        Self {
            block_type: u32::from_le_bytes(bytes[0..4].try_into().expect("4 bytes")),
            length: u32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes")),
            channel_id: u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes")),
            flags: u32::from_le_bytes(bytes[12..16].try_into().expect("4 bytes")),
        }
    }
}

/// One `struct mVideoLogChannel`.
pub(crate) struct Channel {
    pub(crate) buffer: CircleBuffer,
    pub(crate) injected_buffer: CircleBuffer,
    pub(crate) buffer_remaining: usize,
    pub(crate) current_pointer: u64,

    pub(crate) injecting: bool,
    pub(crate) injection_point: InjectionPoint,
    pub(crate) ignore_packets: u32,

    pub(crate) inflating: bool,
    pub(crate) inflate: Decompress,
    /// Bytes read from the backing store but not yet consumed by the inflate stream.
    ///
    /// The C original calls this `inflateStream.avail_in` plus its `fbuffer` contents.
    pub(crate) pending: Vec<u8>,
}

impl Channel {
    /// A channel slot as `memset(context, 0, ...)` leaves it: no buffers allocated.
    fn empty() -> Self {
        Self {
            buffer: CircleBuffer::new(0),
            injected_buffer: CircleBuffer::new(0),
            buffer_remaining: 0,
            current_pointer: 0,
            injecting: false,
            injection_point: InjectionPoint::Immediate,
            ignore_packets: 0,
            inflating: false,
            inflate: Decompress::new(true),
            pending: Vec::new(),
        }
    }

    /// A channel after `mCircleBufferInit(..., BUFFER_BASE_SIZE)`.
    fn fresh() -> Self {
        let mut channel = Self::empty();
        channel.buffer = CircleBuffer::new(BUFFER_BASE_SIZE);
        channel.injected_buffer = CircleBuffer::new(BUFFER_BASE_SIZE);
        channel
    }

    pub(crate) fn selected(&mut self, injecting: bool) -> &mut CircleBuffer {
        if injecting {
            &mut self.injected_buffer
        } else {
            &mut self.buffer
        }
    }
}

/// The state shared by a [`LogContext`] and every [`crate::Logger`] attached to it.
pub(crate) struct Inner {
    pub(crate) initial_state: Vec<u8>,
    pub(crate) channels: [Channel; MAX_CHANNELS],
    pub(crate) n_channels: usize,
    pub(crate) write: bool,
    pub(crate) compression: bool,
    pub(crate) active_channel: usize,
    pub(crate) backing: Option<Box<dyn VFile>>,
}

impl Inner {
    fn new(write: bool) -> Self {
        Self {
            initial_state: Vec::new(),
            channels: std::array::from_fn(|_| Channel::empty()),
            n_channels: 0,
            write,
            compression: true,
            active_channel: 0,
            backing: None,
        }
    }

    fn write_bytes(&mut self, data: &[u8]) {
        if let Some(backing) = self.backing.as_deref_mut() {
            let _ = backing.write(data);
        }
    }

    fn write_block(&mut self, header: BlockHeader) {
        self.write_bytes(&header.to_bytes());
    }

    fn seek_current(&mut self) -> u64 {
        self.backing
            .as_deref_mut()
            .and_then(|backing| backing.seek(SeekFrom::Current(0)).ok())
            .unwrap_or(0)
    }

    /// `_readHeader`.
    fn read_header(&mut self) -> bool {
        let Some(backing) = self.backing.as_deref_mut() else {
            return false;
        };
        if backing.seek(SeekFrom::Start(0)).is_err() {
            return false;
        }
        let mut raw = [0u8; 16];
        if read_exactly(backing, &mut raw).is_none() {
            return false;
        }
        if raw[0..4] != MAGIC {
            return false;
        }

        let n_channels = u32::from_le_bytes(raw[12..16].try_into().expect("4 bytes")) as usize;
        if n_channels > MAX_CHANNELS {
            self.n_channels = 0;
            return false;
        }
        self.n_channels = n_channels;

        let flags = u32::from_le_bytes(raw[4..8].try_into().expect("4 bytes"));
        if flags & FLAG_HAS_INITIAL_STATE != 0 {
            let Some(header) = read_block_header(backing) else {
                return false;
            };
            if header.block_type != BLOCK_INITIAL_STATE || header.length == 0 {
                return false;
            }
            self.initial_state = Vec::new();
            if header.flags & FLAG_BLOCK_COMPRESSED != 0 {
                let length = header.length as usize;
                let Some(compressed) = read_available(backing, length) else {
                    return false;
                };
                let Some(state) = inflate(&compressed) else {
                    return false;
                };
                self.initial_state = state;
            } else {
                let mut state = vec![0u8; header.length as usize];
                // The C build issues a single read; a short read leaves the tail zeroed.
                let _ = backing.read(&mut state);
                self.initial_state = state;
            }
        }
        true
    }

    /// `_flushBuffer`.
    fn flush_buffer(&mut self) {
        if self.compression {
            self.flush_buffer_compressed();
            return;
        }

        let id = self.active_channel;
        let size = self.channels[id].buffer.size();
        if size == 0 {
            return;
        }
        let header = BlockHeader {
            block_type: BLOCK_DATA,
            length: size as u32,
            channel_id: id as u32,
            flags: 0,
        };

        let mut backing = self.backing.take();
        if let Some(backing) = backing.as_deref_mut() {
            let _ = backing.write(&header.to_bytes());
            let buffer = &mut self.channels[id].buffer;
            let mut chunk = [0u8; 0x800];
            while buffer.size() > 0 {
                let length = buffer.size().min(chunk.len());
                let read = buffer.read(&mut chunk[..length]);
                if read == 0 {
                    break;
                }
                let _ = backing.write(&chunk[..read]);
            }
        }
        self.backing = backing;
    }

    /// `_flushBufferCompressed`.
    fn flush_buffer_compressed(&mut self) {
        let id = self.active_channel;
        if self.channels[id].buffer.size() == 0 {
            return;
        }

        // `_compress` drains the circle buffer through a VFileFIFO in 0x800-byte reads.
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(9));
        {
            let buffer = &mut self.channels[id].buffer;
            let mut chunk = [0u8; 0x800];
            while buffer.size() > 0 {
                let length = buffer.size().min(chunk.len());
                let read = buffer.read(&mut chunk[..length]);
                if read == 0 {
                    break;
                }
                if encoder.write_all(&chunk[..read]).is_err() {
                    break;
                }
            }
        }
        let compressed = encoder.finish().unwrap_or_default();

        let header = BlockHeader {
            block_type: BLOCK_DATA,
            length: compressed.len() as u32,
            channel_id: id as u32,
            flags: FLAG_BLOCK_COMPRESSED,
        };
        self.write_block(header);
        self.write_bytes(&compressed);
    }

    /// `_fillBuffer`: tops up `channelId`'s buffer by up to `length` logical bytes.
    fn fill_buffer(&mut self, channel_id: usize, mut length: usize) -> bool {
        let pointer = self.channels[channel_id].current_pointer;
        if let Some(backing) = self.backing.as_deref_mut() {
            let _ = backing.seek(SeekFrom::Start(pointer));
        }

        while length > 0 {
            let buffer_remaining = self.channels[channel_id].buffer_remaining;
            if buffer_remaining != 0 {
                if self.channels[channel_id].inflating {
                    length -= read_buffer_compressed(self, channel_id, length);
                    continue;
                }
                let mut remaining = buffer_remaining;
                if remaining > length {
                    remaining = length;
                }
                read_buffer(self, channel_id, remaining);
                length -= remaining;
                continue;
            }

            let Some(backing) = self.backing.as_deref_mut() else {
                return false;
            };
            let Some(header) = read_block_header(backing) else {
                return false;
            };
            if header.block_type == BLOCK_FOOTER {
                return true;
            }
            if header.channel_id as usize != channel_id || header.block_type != BLOCK_DATA {
                let _ = backing.seek(SeekFrom::Current(i64::from(header.length)));
                continue;
            }
            let pointer = backing.seek(SeekFrom::Current(0)).unwrap_or_default();
            self.channels[channel_id].current_pointer = pointer;
            if header.length == 0 {
                continue;
            }
            self.channels[channel_id].buffer_remaining = header.length as usize;
            if header.flags & FLAG_BLOCK_COMPRESSED != 0 {
                length -= read_buffer_compressed(self, channel_id, length);
            }
        }
        true
    }
}

/// The C `struct mVideoLogContext` handle.
pub struct LogContext {
    pub(crate) inner: Rc<RefCell<Inner>>,
}

impl LogContext {
    /// `mVideoLogContextCreate`. `None` creates a read-only context, like passing a null core.
    ///
    /// In write mode the core's savestate is captured before `start_video_log` runs, so the
    /// core may adjust the initial state from its hook like the GBA/GB cores do.
    pub fn create(core: Option<&mut dyn Core>) -> Self {
        let mut context = Self {
            inner: Rc::new(RefCell::new(Inner::new(core.is_some()))),
        };
        if let Some(core) = core {
            let mut file = MemoryFile::new();
            let _ = core.save_state(&mut file);
            let state = file.into_vec();
            context.inner.borrow_mut().initial_state = state;
            core.start_video_log(&mut context);
        }
        context
    }

    /// `context->nChannels`.
    #[must_use]
    pub fn n_channels(&self) -> usize {
        self.inner.borrow().n_channels
    }

    /// Whether this context was created for writing (`context->write`).
    #[must_use]
    pub fn is_write(&self) -> bool {
        self.inner.borrow().write
    }

    /// `mVideoLoggerAddChannel`.
    pub fn add_channel(&mut self) -> Option<usize> {
        let mut inner = self.inner.borrow_mut();
        if inner.n_channels >= MAX_CHANNELS {
            return None;
        }
        let id = inner.n_channels;
        inner.n_channels += 1;
        inner.channels[id] = Channel::fresh();
        Some(id)
    }

    /// `mVideoLoggerAttachChannel`'s bounds check, returning the shared state and channel id.
    pub(crate) fn channel_handle(&self, channel_id: usize) -> Option<(Rc<RefCell<Inner>>, usize)> {
        if channel_id < self.inner.borrow().n_channels {
            Some((Rc::clone(&self.inner), channel_id))
        } else {
            None
        }
    }

    /// `mVideoLogContextSetOutput`.
    pub fn set_output(&mut self, vf: Box<dyn VFile>) {
        let mut vf = vf;
        let _ = vf.truncate(0);
        let _ = vf.seek(SeekFrom::Start(0));
        self.inner.borrow_mut().backing = Some(vf);
    }

    /// `mVideoLogContextSetCompression`.
    pub fn set_compression(&mut self, compression: bool) {
        self.inner.borrow_mut().compression = compression;
    }

    /// `mVideoLogContextWriteHeader`.
    ///
    /// An empty initial state is written as absent, the equivalent of the C null pointer for
    /// a core that produced no savestate bytes.
    pub fn write_header(&mut self, core: &dyn Core) {
        let mut inner = self.inner.borrow_mut();
        let n_channels = inner.n_channels;
        let has_state = !inner.initial_state.is_empty();

        let mut raw = [0u8; 16];
        raw[0..4].copy_from_slice(&MAGIC);
        let flags = if has_state { FLAG_HAS_INITIAL_STATE } else { 0 };
        raw[4..8].copy_from_slice(&flags.to_le_bytes());
        raw[8..12].copy_from_slice(&(core.platform().raw() as u32).to_le_bytes());
        raw[12..16].copy_from_slice(&(n_channels as u32).to_le_bytes());
        inner.write_bytes(&raw);

        if has_state {
            if inner.compression {
                let compressed = deflate(&inner.initial_state);
                inner.write_block(BlockHeader {
                    block_type: BLOCK_INITIAL_STATE,
                    length: compressed.len() as u32,
                    channel_id: 0,
                    flags: FLAG_BLOCK_COMPRESSED,
                });
                inner.write_bytes(&compressed);
            } else {
                let length = inner.initial_state.len() as u32;
                inner.write_block(BlockHeader {
                    block_type: BLOCK_INITIAL_STATE,
                    length,
                    channel_id: 0,
                    flags: 0,
                });
                let state = std::mem::take(&mut inner.initial_state);
                inner.write_bytes(&state);
                inner.initial_state = state;
            }
        }

        for i in 0..n_channels {
            inner.write_block(BlockHeader {
                block_type: BLOCK_CHANNEL_HEADER,
                length: 0,
                channel_id: i as u32,
                flags: 0,
            });
        }
    }

    /// `mVideoLogContextLoad`.
    pub fn load(&mut self, vf: Box<dyn VFile>) -> bool {
        let mut inner = self.inner.borrow_mut();
        inner.backing = Some(vf);
        if !inner.read_header() {
            return false;
        }
        let pointer = inner.seek_current();
        for i in 0..inner.n_channels {
            inner.channels[i] = Channel::fresh();
            inner.channels[i].buffer_remaining = 0;
            inner.channels[i].current_pointer = pointer;
        }
        true
    }

    /// `mVideoLogContextDestroy`.
    ///
    /// Returns the backing store when `close` is false, mirroring the C contract where the
    /// caller keeps ownership of the `VFile`.
    pub fn destroy(self, core: Option<&mut dyn Core>, close: bool) -> Option<Box<dyn VFile>> {
        {
            let mut inner = self.inner.borrow_mut();
            if inner.write {
                inner.flush_buffer();
                inner.write_block(BlockHeader {
                    block_type: BLOCK_FOOTER,
                    length: 0,
                    channel_id: 0,
                    flags: 0,
                });
            }
        }
        if let Some(core) = core {
            core.end_video_log();
        }
        let backing = self.inner.borrow_mut().backing.take();
        if close { None } else { backing }
    }

    /// `mVideoLogContextRewind`.
    ///
    /// The header is re-read before the core restores the initial state; a corrupt header is
    /// ignored here exactly like the C original, which does not check `_readHeader`'s result.
    pub fn rewind(&mut self, core: Option<&mut dyn Core>) {
        let initial = {
            let mut inner = self.inner.borrow_mut();
            let _ = inner.read_header();
            inner.initial_state.clone()
        };

        if let Some(core) = core {
            let state_size = core.state_size();
            let mut file = if initial.len() < state_size {
                // `VFileMemChunk(NULL, stateSize)` then a write leaves the file positioned
                // after the initial state, so `mCoreLoadStateNamed` reads the zero tail.
                let mut padded = vec![0u8; state_size];
                padded[..initial.len()].copy_from_slice(&initial);
                let mut file = MemoryFile::from_bytes(&padded);
                let _ = file.seek(SeekFrom::Start(initial.len() as u64));
                file
            } else {
                MemoryFile::from_bytes(&initial)
            };
            let _ = core.load_state(&mut file);
        }

        let mut inner = self.inner.borrow_mut();
        let pointer = inner.seek_current();
        for channel in &mut inner.channels {
            channel.buffer.clear();
            channel.injected_buffer.clear();
            channel.buffer_remaining = 0;
            channel.current_pointer = pointer;
            channel.inflating = false;
            channel.pending.clear();
        }
    }

    /// `mVideoLogContextInitialState`: a copy of the initial savestate.
    #[must_use]
    pub fn initial_state(&self) -> Vec<u8> {
        self.inner.borrow().initial_state.clone()
    }

    /// `mVideoLogContextInitialState`'s `size` output.
    #[must_use]
    pub fn initial_state_size(&self) -> usize {
        self.inner.borrow().initial_state.len()
    }

    /// Replaces the initial savestate, the mutation a core makes from `start_video_log`.
    pub fn set_initial_state(&mut self, state: Vec<u8>) {
        self.inner.borrow_mut().initial_state = state;
    }
}

/// `mVideoLoggerWriteChannel`.
pub(crate) fn write_channel(inner: &mut Inner, channel_id: usize, data: &[u8]) -> usize {
    if channel_id != inner.active_channel {
        inner.flush_buffer();
        inner.active_channel = channel_id;
    }

    let injecting = inner.channels[channel_id].injecting;
    let buffer = inner.channels[channel_id].selected(injecting);
    if buffer.capacity().saturating_sub(buffer.size()) < data.len() {
        inner.flush_buffer();
        let buffer = inner.channels[channel_id].selected(injecting);
        if buffer.capacity() < data.len() {
            let capacity = to_pow2(data.len().checked_shl(1).unwrap_or(usize::MAX));
            *buffer = CircleBuffer::new(capacity);
        }
    }

    let buffer = inner.channels[channel_id].selected(injecting);
    let written = buffer.write(data);
    if buffer.capacity() == buffer.size() {
        inner.flush_buffer();
    }
    written
}

/// `mVideoLoggerReadChannel`. `output` is `None` for the C `data == NULL` case.
pub(crate) fn read_channel(
    inner: &mut Inner,
    channel_id: usize,
    mut output: Option<&mut [u8]>,
    mut length: usize,
) -> usize {
    if channel_id >= MAX_CHANNELS {
        return 0;
    }
    let injecting = inner.channels[channel_id].injecting;
    let mut offset = 0;

    let size = inner.channels[channel_id].selected(injecting).size();
    if size >= length {
        return channel_read(
            inner,
            channel_id,
            injecting,
            &mut output,
            &mut offset,
            length,
        );
    }

    let mut total = 0;
    if size > 0 {
        let first = size.min(length);
        total += channel_read(
            inner,
            channel_id,
            injecting,
            &mut output,
            &mut offset,
            first,
        );
        if total == 0 {
            return total;
        }
        length -= total;
    }

    if injecting || !inner.fill_buffer(channel_id, BUFFER_BASE_SIZE) {
        return total;
    }
    total += channel_read(
        inner,
        channel_id,
        injecting,
        &mut output,
        &mut offset,
        length,
    );
    total
}

/// One `mCircleBufferRead` from the selected channel buffer.
fn channel_read(
    inner: &mut Inner,
    channel_id: usize,
    injecting: bool,
    output: &mut Option<&mut [u8]>,
    offset: &mut usize,
    length: usize,
) -> usize {
    let buffer = inner.channels[channel_id].selected(injecting);
    let length = length.min(buffer.size());
    match output {
        Some(slice) => {
            let end = (*offset + length).min(slice.len());
            let read = buffer.read(&mut slice[*offset..end]);
            *offset += read;
            read
        }
        None => buffer.discard(length),
    }
}

/// `_readBuffer`.
fn read_buffer(inner: &mut Inner, channel_id: usize, mut length: usize) {
    let mut chunk = [0u8; 0x800];
    while length > 0 {
        let this_read = length.min(chunk.len());
        let Some(backing) = inner.backing.as_deref_mut() else {
            return;
        };
        let read = backing.read(&mut chunk[..this_read]).unwrap_or(0);
        if read == 0 {
            return;
        }
        let channel = &mut inner.channels[channel_id];
        let written = channel.buffer.write(&chunk[..read]);
        length -= written;
        channel.buffer_remaining = channel.buffer_remaining.saturating_sub(written);
        channel.current_pointer += written as u64;
        if written < read {
            break;
        }
    }
}

/// `_readBufferCompressed`, following the C state machine including its `avail_in` reset.
fn read_buffer_compressed(inner: &mut Inner, channel_id: usize, mut length: usize) -> usize {
    let mut read = 0;
    let mut fbuffer = [0u8; 0x400];
    let mut zbuffer = [0u8; 0x800];

    let Inner {
        channels, backing, ..
    } = inner;
    let channel = &mut channels[channel_id];
    channel.pending.clear();

    while length > 0 {
        let this_write = length.min(zbuffer.len());
        let mut from_input = true;

        let use_pending = channel.inflating && !channel.pending.is_empty();
        if !use_pending {
            if channel.buffer_remaining > 0 {
                let this_read = channel.buffer_remaining.min(fbuffer.len());
                let read = backing
                    .as_deref_mut()
                    .and_then(|backing| backing.read(&mut fbuffer[..this_read]).ok())
                    .unwrap_or(0);
                if read == 0 {
                    break;
                }
                channel.pending.clear();
                channel.pending.extend_from_slice(&fbuffer[..read]);
                if !channel.inflating {
                    channel.inflate.reset(true);
                    channel.inflating = true;
                }
            } else {
                from_input = false;
            }
        }

        let before_in = channel.inflate.total_in();
        let before_out = channel.inflate.total_out();
        let input: &[u8] = if from_input { &channel.pending } else { &[] };
        let status =
            channel
                .inflate
                .decompress(input, &mut zbuffer[..this_write], FlushDecompress::None);
        let consumed = (channel.inflate.total_in() - before_in) as usize;
        let produced = (channel.inflate.total_out() - before_out) as usize;

        if from_input {
            channel.pending.drain(..consumed);
            channel.current_pointer += consumed as u64;
            channel.buffer_remaining = channel.buffer_remaining.saturating_sub(consumed);
        }

        let ended = match status {
            Ok(Status::Ok) => false,
            Ok(Status::StreamEnd) => {
                channel.inflating = false;
                true
            }
            _ => {
                channel.inflating = false;
                break;
            }
        };

        let written = channel.buffer.write(&zbuffer[..produced]);
        length -= written;
        read += written;
        if ended || !channel.inflating {
            break;
        }
    }
    read
}

/// Reads a `mVLBlockHeader` and applies the `MAX_BLOCK_SIZE` sanity check.
fn read_block_header(backing: &mut dyn VFile) -> Option<BlockHeader> {
    let mut raw = [0u8; 16];
    read_exactly(backing, &mut raw)?;
    let header = BlockHeader::from_bytes(&raw);
    if header.length as usize > MAX_BLOCK_SIZE {
        return None;
    }
    Some(header)
}

/// One C `vf->read` that must fill `buffer` completely.
fn read_exactly(backing: &mut dyn VFile, buffer: &mut [u8]) -> Option<usize> {
    let read = backing.read(buffer).ok()?;
    (read == buffer.len()).then_some(read)
}

/// Reads exactly `length` bytes in the C 0x400-byte chunks.
///
/// `_decompress` reports failure when the file ends before the declared block does, even if
/// the zlib stream itself happens to have completed, so a short read is an error here too.
fn read_available(backing: &mut dyn VFile, length: usize) -> Option<Vec<u8>> {
    let mut data = Vec::with_capacity(length);
    let mut chunk = [0u8; 0x400];
    let mut remaining = length;
    while remaining > 0 {
        let this_read = remaining.min(chunk.len());
        let read = backing.read(&mut chunk[..this_read]).ok()?;
        if read == 0 {
            return None;
        }
        data.extend_from_slice(&chunk[..read]);
        remaining -= read;
    }
    Some(data)
}

/// `_compress` for a fully buffered initial state.
fn deflate(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(9));
    let mut offset = 0;
    while offset < data.len() {
        let end = (offset + 0x800).min(data.len());
        if encoder.write_all(&data[offset..end]).is_err() {
            return Vec::new();
        }
        offset = end;
    }
    encoder.finish().unwrap_or_default()
}

/// `_decompress` for the initial-state block.
///
/// Like the C version, a stream that ends without consuming every byte fails, and a stream
/// that consumes every byte without reaching `Z_STREAM_END` succeeds with the bytes decoded
/// so far.
fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut decompress = Decompress::new(true);
    let mut output = Vec::new();
    let mut input = data;
    let mut buffer = [0u8; 0x800];
    loop {
        let before_in = decompress.total_in();
        let before_out = decompress.total_out();
        let status = decompress
            .decompress(input, &mut buffer, FlushDecompress::None)
            .ok()?;
        let consumed = (decompress.total_in() - before_in) as usize;
        let produced = (decompress.total_out() - before_out) as usize;
        output.extend_from_slice(&buffer[..produced]);
        input = &input[consumed..];

        match status {
            Status::StreamEnd => {
                return input.is_empty().then_some(output);
            }
            Status::Ok if consumed != 0 || produced != 0 => {}
            Status::Ok | Status::BufError => {
                return input.is_empty().then_some(output);
            }
        }
    }
}

/// `toPow2`.
fn to_pow2(bits: usize) -> usize {
    if bits == 0 {
        0
    } else {
        bits.next_power_of_two()
    }
}

/// The platform recorded in a log, or [`Platform::None`] if `vf` is not a video log.
///
/// `_mVideoLogDescriptor` plus `mVideoLogIsCompatible`.
pub fn is_compatible(vf: &mut dyn VFile) -> Platform {
    match descriptor_platform(vf) {
        Some(platform) => platform,
        None => Platform::None,
    }
}

/// `mVideoLogCoreFind`.
///
/// The C build has one compile-time factory per supported platform; this port takes the
/// factory from the caller so it does not need to depend on the GBA and GB core crates.
pub fn core_find(
    vf: &mut dyn VFile,
    mut open: impl FnMut(Platform) -> Option<Box<dyn Core>>,
) -> Option<Box<dyn Core>> {
    let platform = descriptor_platform(vf)?;
    open(platform)
}

fn descriptor_platform(vf: &mut dyn VFile) -> Option<Platform> {
    if vf.seek(SeekFrom::Start(0)).is_err() {
        return None;
    }
    let mut raw = [0u8; 16];
    read_exactly(vf, &mut raw)?;
    if raw[0..4] != MAGIC {
        return None;
    }
    let platform = u32::from_le_bytes(raw[8..12].try_into().expect("4 bytes"));
    match platform {
        0 => Some(Platform::Gba),
        1 => Some(Platform::Gb),
        _ => None,
    }
}
