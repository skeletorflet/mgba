//! Bootstrap of the native Rust frontend for mGBA.
//!
//! The window, input, frame pacing and audio output are Rust. The emulator core is still the C
//! one during the migration; `src/shim.c` is the only C code the app calls, and the ported Rust
//! modules replace pieces of it as they land.

use std::collections::VecDeque;
use std::ffi::{CString, c_char};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};


#[repr(C)]
struct MgbaRs {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn mgba_rs_open(path: *const c_char) -> *mut MgbaRs;
    fn mgba_rs_close(core: *mut MgbaRs);
    fn mgba_rs_run_frame(core: *mut MgbaRs);
    fn mgba_rs_set_keys(core: *mut MgbaRs, keys: u32);
    fn mgba_rs_video(
        core: *mut MgbaRs,
        width: *mut u32,
        height: *mut u32,
        stride: *mut u32,
    ) -> *const u32;
    fn mgba_rs_read_audio(core: *mut MgbaRs, out: *mut i16, max_frames: usize) -> usize;
    fn mgba_rs_audio_rate(core: *mut MgbaRs) -> u32;
    fn mgba_rs_fps(core: *mut MgbaRs) -> f64;
}

struct Core {
    raw: *mut MgbaRs,
}

impl Core {
    fn open(path: &str) -> Result<Self, String> {
        let path =
            CString::new(path).map_err(|_| "the ROM path contains a NUL byte".to_string())?;
        // SAFETY: the C shim owns the core and validates the path.
        let raw = unsafe { mgba_rs_open(path.as_ptr()) };
        if raw.is_null() {
            return Err("mGBA could not load the ROM (unsupported file or missing data)".into());
        }
        Ok(Self { raw })
    }

    fn fps(&self) -> f64 {
        // SAFETY: `raw` is a live core from `mgba_rs_open`.
        unsafe { mgba_rs_fps(self.raw) }
    }

    fn audio_rate(&self) -> u32 {
        // SAFETY: same as above.
        unsafe { mgba_rs_audio_rate(self.raw) }
    }

    fn set_keys(&mut self, keys: u32) {
        // SAFETY: same as above.
        unsafe { mgba_rs_set_keys(self.raw, keys) };
    }

    fn run_frame(&mut self) {
        // SAFETY: same as above.
        unsafe { mgba_rs_run_frame(self.raw) };
    }

    /// The core's framebuffer as mGBA colors (`0x00BBGGRR`), with the given stride.
    fn video(&self) -> (u32, u32, u32, &[u32]) {
        let mut width = 0;
        let mut height = 0;
        let mut stride = 0;
        // SAFETY: the shim returns a pointer into its own allocation, valid until the next frame.
        let ptr = unsafe { mgba_rs_video(self.raw, &mut width, &mut height, &mut stride) };
        if ptr.is_null() || width == 0 || height == 0 {
            return (0, 0, 0, &[]);
        }
        let len = (stride as usize) * (height as usize);
        // SAFETY: the shim guarantees `stride * height` readable pixels.
        let pixels = unsafe { std::slice::from_raw_parts(ptr, len) };
        (width, height, stride, pixels)
    }

    fn read_audio(&mut self, out: &mut [i16]) -> usize {
        let frames = out.len() / 2;
        // SAFETY: `out` holds `frames * 2` writable i16 values.
        unsafe { mgba_rs_read_audio(self.raw, out.as_mut_ptr(), frames) }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `mgba_rs_open` and is closed once.
        unsafe { mgba_rs_close(self.raw) };
    }
}

struct AudioOutput {
    _stream: cpal::Stream,
    sample_rate: u32,
    channels: usize,
    queue: Arc<Mutex<VecDeque<f32>>>,
}

impl AudioOutput {
    fn open() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no default audio output device".to_string())?;
        let supported = device
            .default_output_config()
            .map_err(|e| format!("no output configuration: {e}"))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let sample_rate = config.sample_rate.0;
        let channels = config.channels as usize;
        let queue: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::with_capacity(48_000)));
        let err_fn = |err| eprintln!("audio: {err}");

        let stream = match sample_format {
            SampleFormat::F32 => {
                let queue = Arc::clone(&queue);
                device
                    .build_output_stream(
                        &config,
                        move |data: &mut [f32], _| fill_output(data, channels, &queue),
                        err_fn,
                        None,
                    )
                    .map_err(|e| format!("audio stream: {e}"))?
            }
            SampleFormat::I16 => {
                let queue = Arc::clone(&queue);
                device
                    .build_output_stream(
                        &config,
                        move |data: &mut [i16], _| {
                            let mut scratch = vec![0.0f32; data.len()];
                            fill_output(&mut scratch, channels, &queue);
                            for (dst, src) in data.iter_mut().zip(scratch) {
                                *dst = (src.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                            }
                        },
                        err_fn,
                        None,
                    )
                    .map_err(|e| format!("audio stream: {e}"))?
            }
            format => return Err(format!("unsupported audio sample format: {format:?}")),
        };
        stream.play().map_err(|e| format!("audio start: {e}"))?;

        Ok(Self {
            _stream: stream,
            sample_rate,
            channels,
            queue,
        })
    }

    fn push(&self, resampled: &[f32]) {
        let mut queue = match self.queue.lock() {
            Ok(queue) => queue,
            Err(_) => return,
        };
        queue.extend(resampled.iter().copied());
        // Keep at most ~0.25 s queued; drop the oldest audio if the device falls behind.
        let limit = (self.sample_rate as usize) * self.channels / 4;
        while queue.len() > limit {
            queue.pop_front();
        }
    }
}

fn fill_output(data: &mut [f32], channels: usize, queue: &Arc<Mutex<VecDeque<f32>>>) {
    let mut queue = match queue.try_lock() {
        Ok(queue) => queue,
        Err(_) => {
            data.fill(0.0);
            return;
        }
    };
    for frame in data.chunks_mut(channels) {
        let left = queue.pop_front().unwrap_or(0.0);
        let right = queue.pop_front().unwrap_or(left);
        if channels == 1 {
            frame[0] = (left + right) * 0.5;
        } else {
            frame[0] = left;
            frame[1] = right;
            for sample in &mut frame[2..] {
                *sample = 0.0;
            }
        }
    }
}

/// Nearest-neighbour resampling from the core's rate to the device's rate.
fn resample(frames: &[i16], in_rate: u32, out_rate: u32) -> Vec<f32> {
    if frames.is_empty() || in_rate == 0 || out_rate == 0 {
        return Vec::new();
    }
    let count = frames.len() / 2;
    let out_count = ((count as u64 * out_rate as u64 + in_rate as u64 / 2) / in_rate as u64) as usize;
    let mut out = Vec::with_capacity(out_count * 2);
    for i in 0..out_count {
        let src = ((i as u64 * in_rate as u64) / out_rate as u64) as usize;
        let src = src.min(count - 1);
        out.push(frames[src * 2] as f32 / 32768.0);
        out.push(frames[src * 2 + 1] as f32 / 32768.0);
    }
    out
}

fn color_to_xrgb(pixel: u32) -> u32 {
    // mGBA: 0x00BBGGRR. softbuffer: 0x00RRGGBB.
    ((pixel & 0xFF) << 16) | (pixel & 0xFF00) | ((pixel >> 16) & 0xFF)
}

struct State {
    window: Arc<Window>,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    core: Core,
    audio: AudioOutput,
    next_frame: Instant,
    keys: u32,
    audio_buffer: Vec<i16>,
}

impl State {
    fn new(event_loop: &ActiveEventLoop, rom: &str) -> Result<Self, String> {
        let attributes = Window::default_attributes()
            .with_title("mGBA Rust")
            .with_inner_size(winit::dpi::LogicalSize::new(720u32, 480u32));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| format!("window: {e}"))?,
        );

        let context = softbuffer::Context::new(window.clone())
            .map_err(|e| format!("display: {e}"))?;
        let surface = softbuffer::Surface::new(&context, window.clone())
            .map_err(|e| format!("surface: {e}"))?;

        let core = Core::open(rom)?;
        let audio = AudioOutput::open()?;
        let fps = core.fps();
        if !(1.0..=240.0).contains(&fps) {
            return Err(format!("the core reports an unusual frame rate: {fps}"));
        }
        let now = Instant::now();
        Ok(Self {
            window,
            surface,
            core,
            audio,
            next_frame: now,
            keys: 0,
            audio_buffer: vec![0; 8192 * 2],
        })
    }

    fn step(&mut self) {
        self.core.set_keys(self.keys);
        self.core.run_frame();

        let frames = self.core.read_audio(&mut self.audio_buffer);
        if frames > 0 {
            let in_rate = self.core.audio_rate();
            let out_rate = self.audio.sample_rate;
            let samples = &self.audio_buffer[..frames * 2];
            let resampled = resample(samples, in_rate, out_rate);
            self.audio.push(&resampled);
        }
    }

    fn draw(&mut self) {
        let size = self.window.inner_size();
        let Some(width) = NonZeroU32::new(size.width) else {
            return;
        };
        let Some(height) = NonZeroU32::new(size.height) else {
            return;
        };
        if self.surface.resize(width, height).is_err() {
            return;
        }
        let (gw, gh, stride, pixels) = self.core.video();
        if gw == 0 || gh == 0 {
            return;
        }
        let Ok(mut buffer) = self.surface.buffer_mut() else {
            return;
        };
        let sw = width.get() as usize;
        let sh = height.get() as usize;
        buffer.fill(0);

        let scale = (sw as f64 / gw as f64).min(sh as f64 / gh as f64);
        let dw = ((gw as f64 * scale) as usize).max(1);
        let dh = ((gh as f64 * scale) as usize).max(1);
        let ox = (sw - dw) / 2;
        let oy = (sh - dh) / 2;

        for y in 0..dh {
            let sy = y * gh as usize / dh;
            let row = sy * stride as usize;
            let dst_row = (oy + y) * sw + ox;
            for x in 0..dw {
                let sx = x * gw as usize / dw;
                buffer[dst_row + x] = color_to_xrgb(pixels[row + sx]);
            }
        }
        let _ = buffer.present();
    }

    fn set_key(&mut self, code: KeyCode, pressed: bool) {
        let bit = match code {
            KeyCode::KeyZ => 1 << 0,              // A
            KeyCode::KeyX => 1 << 1,              // B
            KeyCode::Backspace => 1 << 2,         // Select
            KeyCode::Enter => 1 << 3,             // Start
            KeyCode::ArrowRight => 1 << 4,        // Right
            KeyCode::ArrowLeft => 1 << 5,         // Left
            KeyCode::ArrowUp => 1 << 6,           // Up
            KeyCode::ArrowDown => 1 << 7,         // Down
            KeyCode::KeyS => 1 << 8,              // R
            KeyCode::KeyA => 1 << 9,              // L
            _ => return,
        };
        if pressed {
            self.keys |= bit;
        } else {
            self.keys &= !bit;
        }
        // Keep the core's view current even between frames.
        self.core.set_keys(self.keys);
    }
}

struct App {
    rom: String,
    state: Option<State>,
    error: Option<String>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match State::new(event_loop, &self.rom) {
            Ok(state) => self.state = Some(state),
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) => state.draw(),
            WindowEvent::RedrawRequested => state.draw(),
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state: key_state,
                        repeat: false,
                        ..
                    },
                ..
            } => {
                if code == KeyCode::Escape && key_state == ElementState::Pressed {
                    event_loop.exit();
                    return;
                }
                state.set_key(code, key_state == ElementState::Pressed);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let now = Instant::now();
        if now >= state.next_frame {
            state.step();
            let period = Duration::from_secs_f64(1.0 / state.core.fps());
            state.next_frame += period;
            if state.next_frame < now {
                state.next_frame = now + period;
            }
            state.window.request_redraw();
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(state.next_frame));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rom = std::env::args().nth(1);
    let Some(rom) = rom else {
        eprintln!("usage: mgba-app <rom.gba|rom.gb|rom.gbc>");
        std::process::exit(2);
    };
    if rom == "--help" || rom == "-h" {
        println!("usage: mgba-app <rom.gba|rom.gb|rom.gbc>");
        println!("keys: Z=A, X=B, Backspace=Select, Enter=Start, arrows=d-pad, A=L, S=R, Esc=quit");
        return Ok(());
    }

    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App {
        rom,
        state: None,
        error: None,
    };
    event_loop.run_app(&mut app)?;
    if let Some(error) = app.error {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
    Ok(())
}
