//! Live window presentation for the runner.
//!
//! The window is a [`minifb`] window sized to an integer multiple of the native framebuffer
//! (160x144 for Game Boy, 256x224 when the full SGB border is presented, 240x160 for Game Boy
//! Advance). Every emulated frame is converted from the renderer's `0x00BBGGRR` pixels to
//! minifb's `0RGB` layout and blitted; minifb's rate limiter paces the loop to 60 frames per
//! second.
//!
//! [`Presentation::keys`] reports the currently pressed emulator buttons, using the bit layout of
//! `enum GBKey` / `enum GBAKey` (active high). Game Boy uses the low eight bits and reads them
//! through [`gb_core::GbCore::set_keys`]; Game Boy Advance uses all ten through
//! [`gba_core::GbaCore::set_keys`]. A connected game controller contributes through
//! [`crate::gamepad::Gamepad`] and the SDL-compatible defaults in `frontend-input`; keyboard
//! bindings are unchanged.
//!
//! A presentation can also run without a window (`dry_run`), which exercises the same framebuffer
//! conversion and frame counting so the presentation path can be smoke-tested on a headless
//! machine. In dry-run mode a scripted Backspace press at two fixed polls drives the same rewind
//! path a live window uses, so `--window-dry-run --rewind` covers it headlessly.

use minifb::{Key, KeyRepeat, Scale, ScaleMode, Window, WindowOptions};

use crate::gamepad::Gamepad;

/// Bit for `GBKey::A` / `GBAKey::A`.
pub const KEY_A: u16 = 1 << 0;
/// Bit for `GBKey::B` / `GBAKey::B`.
pub const KEY_B: u16 = 1 << 1;
/// Bit for `GBKey::Select` / `GBAKey::Select`.
pub const KEY_SELECT: u16 = 1 << 2;
/// Bit for `GBKey::Start` / `GBAKey::Start`.
pub const KEY_START: u16 = 1 << 3;
/// Bit for `GBKey::Right` / `GBAKey::Right`.
pub const KEY_RIGHT: u16 = 1 << 4;
/// Bit for `GBKey::Left` / `GBAKey::Left`.
pub const KEY_LEFT: u16 = 1 << 5;
/// Bit for `GBKey::Up` / `GBAKey::Up`.
pub const KEY_UP: u16 = 1 << 6;
/// Bit for `GBKey::Down` / `GBAKey::Down`.
pub const KEY_DOWN: u16 = 1 << 7;
/// Bit for `GBAKey::R`.
pub const KEY_R: u16 = 1 << 8;
/// Bit for `GBAKey::L`.
pub const KEY_L: u16 = 1 << 9;

/// How to open the live window.
#[derive(Clone, Copy, Debug)]
pub struct PresentOptions {
    /// Integer window scale (1 = native size).
    pub scale: usize,
    /// Convert and count frames without creating a window (headless smoke test).
    pub dry_run: bool,
    /// Open gamepad input when a real window is created (`--gamepad`, on by default).
    pub gamepad: bool,
}

impl Default for PresentOptions {
    fn default() -> Self {
        Self {
            scale: 1,
            dry_run: false,
            gamepad: true,
        }
    }
}

enum Backend {
    Window(Window),
    DryRun,
}

/// A live or dry-run frame presenter around one emulator framebuffer.
pub struct Presentation {
    backend: Backend,
    /// minifb `0RGB` pixels, reused for every frame.
    buffer: Vec<u32>,
    width: usize,
    height: usize,
    presented: u64,
    /// Dry-run Backspace polls answered so far (the scripted rewind smoke test).
    dry_run_polls: u32,
    /// Game controller input, when a real window asked for it.
    gamepad: Option<Gamepad>,
}

impl Presentation {
    /// Opens the window (or prepares the dry-run path) for a `width`x`height` framebuffer.
    ///
    /// The window is opened at `width * scale` by `height * scale`; minifb stretches each native
    /// frame into it. The rate limiter is set to 60 Hz, so [`Self::present`] paces the caller.
    pub fn new(
        title: &str,
        width: usize,
        height: usize,
        options: PresentOptions,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err(format!("invalid framebuffer size {width}x{height}"));
        }
        if options.scale == 0 {
            return Err("window scale must be at least 1".to_owned());
        }
        let window_width = width
            .checked_mul(options.scale)
            .ok_or_else(|| format!("window scale {} is too large", options.scale))?;
        let window_height = height
            .checked_mul(options.scale)
            .ok_or_else(|| format!("window scale {} is too large", options.scale))?;

        let backend = if options.dry_run {
            Backend::DryRun
        } else {
            let mut window = Window::new(
                title,
                window_width,
                window_height,
                WindowOptions {
                    scale: Scale::X1,
                    scale_mode: ScaleMode::Stretch,
                    ..WindowOptions::default()
                },
            )
            .map_err(|error| format!("cannot create window: {error}"))?;
            window.set_target_fps(60);
            Backend::Window(window)
        };

        let gamepad = if options.gamepad && !options.dry_run {
            Gamepad::open().ok()
        } else {
            None
        };

        Ok(Self {
            backend,
            buffer: vec![0; width * height],
            width,
            height,
            presented: 0,
            dry_run_polls: 0,
            gamepad,
        })
    }

    /// Converts and presents one native frame.
    ///
    /// `pixels` is a `0x00BBGGRR` framebuffer with `stride` pixels per row; only the first
    /// `width` columns and `height` rows are used. Returns `false` once the user closed the
    /// window or pressed Esc. Dry runs always return `true`.
    pub fn present(&mut self, pixels: &[u32], stride: usize) -> Result<bool, String> {
        let required = stride
            .checked_mul(self.height)
            .ok_or_else(|| format!("frame stride {stride} is too large"))?;
        if stride < self.width || pixels.len() < required {
            return Err(format!(
                "renderer frame is {} pixels with stride {stride}, expected at least {}x{}",
                pixels.len(),
                self.width,
                self.height
            ));
        }

        for (row, destination) in self.buffer.chunks_exact_mut(self.width).enumerate() {
            let source = &pixels[row * stride..][..self.width];
            for (out, &pixel) in destination.iter_mut().zip(source) {
                *out = ((pixel & 0xFF) << 16) | (pixel & 0x0000_FF00) | ((pixel >> 16) & 0xFF);
            }
        }
        self.presented += 1;

        let Backend::Window(window) = &mut self.backend else {
            return Ok(true);
        };
        window
            .update_with_buffer(&self.buffer, self.width, self.height)
            .map_err(|error| format!("cannot present frame: {error}"))?;
        Ok(window.is_open() && !window.is_key_down(Key::Escape))
    }

    /// The emulator buttons currently held, using the `GBKey`/`GBAKey` bit layout.
    ///
    /// Keyboard mapping: Z = A, X = B, Right Shift = Select, Enter = Start, arrow keys = D-pad,
    /// A = L and S = R (the shoulder buttons are Game Boy Advance only). A connected gamepad is
    /// polled and its bits are added to the same mask.
    pub fn keys(&mut self) -> u16 {
        let gamepad = self.gamepad.as_mut().map_or(0, Gamepad::poll);
        let Backend::Window(window) = &self.backend else {
            return gamepad;
        };
        let mut keys = gamepad;
        let mut press = |key: Key, bit: u16| {
            if window.is_key_down(key) {
                keys |= bit;
            }
        };
        press(Key::Z, KEY_A);
        press(Key::X, KEY_B);
        press(Key::RightShift, KEY_SELECT);
        press(Key::Enter, KEY_START);
        press(Key::Right, KEY_RIGHT);
        press(Key::Left, KEY_LEFT);
        press(Key::Up, KEY_UP);
        press(Key::Down, KEY_DOWN);
        press(Key::A, KEY_L);
        press(Key::S, KEY_R);
        keys
    }

    /// The name of the active gamepad, if one is connected.
    #[must_use]
    pub fn gamepad_name(&self) -> Option<String> {
        self.gamepad.as_ref().and_then(Gamepad::name)
    }

    /// Whether a rewind step was requested.
    ///
    /// A live window reports Backspace presses (edge-triggered, so holding the key does not run
    /// away); a dry run answers two scripted presses, which exercises the same rewind path and
    /// still exits successfully. Poll this once per frame.
    pub fn rewind_pressed(&mut self) -> bool {
        match &self.backend {
            Backend::Window(window) => window.is_key_pressed(Key::Backspace, KeyRepeat::No),
            Backend::DryRun => {
                self.dry_run_polls += 1;
                self.dry_run_polls == 3 || self.dry_run_polls == 6
            }
        }
    }

    /// Frames presented so far (including dry-run frames).
    #[must_use]
    pub fn presented(&self) -> u64 {
        self.presented
    }

    /// Whether this presentation never created a window.
    #[must_use]
    pub fn is_dry_run(&self) -> bool {
        matches!(self.backend, Backend::DryRun)
    }
}
