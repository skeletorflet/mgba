//! SDL2 window, streaming texture and scaling, ported from `sw-sdl2.c`.
//!
//! The texture is `RGB565` at the machine's maximum frame size (240x160 for GBA, 256x224 for a
//! Game Boy so the SGB border fits). Each frame converts the renderer's `0x00BBGGRR` words once
//! into that texture; the visible sub-rectangle is then copied to a logical-size renderer, which
//! keeps the aspect ratio and (with `SDL_RenderSetIntegerScale`) whole-pixel scaling. Window
//! resizes and the fullscreen toggle are handled by the renderer, unlike the C code's manual
//! `windowUpdated` bookkeeping.
//!
//! Pause draws two bars over the last frame: no core state and no extra renderer are involved.

use sdl2::VideoSubsystem;
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect;
use sdl2::render::{BlendMode, Texture, WindowCanvas};
use sdl2::video::{FullscreenType, WindowBuilder};

use crate::frame_to_rgb565;

/// `--scale`/`-1`..`-8`; zero and negative multipliers mean 1x.
#[must_use]
pub const fn clamped_scale(multiplier: i32) -> u32 {
    if multiplier < 1 {
        1
    } else if multiplier > 8 {
        8
    } else {
        multiplier as u32
    }
}

/// The initial window size for a visible frame and a scale multiplier.
#[must_use]
pub const fn window_size(base: (u32, u32), scale: u32) -> (u32, u32) {
    (base.0 * scale, base.1 * scale)
}

/// Viewport state: the integer scale multiplier and the fullscreen flag.
///
/// Keeping the toggle as state makes the Ctrl+F behavior testable without an SDL window; the
/// renderer applies the same transition to `SDL_WINDOW_FULLSCREEN_DESKTOP`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    scale: u32,
    fullscreen: bool,
}

impl Viewport {
    /// `multiplier` is the parsed `--scale`/`-N` value (`0` means unset).
    #[must_use]
    pub const fn new(multiplier: i32, fullscreen: bool) -> Self {
        Self {
            scale: clamped_scale(multiplier),
            fullscreen,
        }
    }

    #[must_use]
    pub const fn scale(self) -> u32 {
        self.scale
    }

    #[must_use]
    pub const fn fullscreen(self) -> bool {
        self.fullscreen
    }

    #[must_use]
    pub const fn window_size(self, base: (u32, u32)) -> (u32, u32) {
        window_size(base, self.scale)
    }

    /// Flips the flag after SDL accepted the transition.
    pub const fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
    }
}

/// The SDL renderer and streaming texture.
pub struct Video {
    canvas: WindowCanvas,
    texture: Texture,
    texture_width: u32,
    texture_height: u32,
    width: u32,
    height: u32,
    viewport: Viewport,
    rgb565: Vec<u8>,
}

impl Video {
    /// Creates the window and renderer for a machine whose visible frame is `base` and whose
    /// renderer can produce up to `max`.
    pub fn new(
        video: &VideoSubsystem,
        title: &str,
        base: (u32, u32),
        max: (u32, u32),
        scale: u32,
        fullscreen: bool,
    ) -> Result<Self, String> {
        let viewport = Viewport {
            scale: clamped_scale(i32::try_from(scale).unwrap_or(1)),
            fullscreen,
        };
        let (width, height) = viewport.window_size(base);
        let window = WindowBuilder::new(video, title, width, height)
            .position_centered()
            .resizable()
            .build()
            .map_err(|error| format!("could not create window: {error}"))?;
        let mut canvas = window
            .into_canvas()
            .build()
            .map_err(|error| format!("could not create renderer: {error}"))?;
        canvas
            .set_logical_size(base.0, base.1)
            .map_err(|error| format!("could not set logical size: {error}"))?;
        // Some drivers (notably the dummy one) do not implement integer scaling; aspect ratio
        // and logical sizing still hold without it.
        let _ = canvas.set_integer_scale(true);
        if fullscreen {
            let _ = canvas.window_mut().set_fullscreen(FullscreenType::Desktop);
        }
        let texture = canvas
            .create_texture_streaming(PixelFormatEnum::RGB565, max.0, max.1)
            .map_err(|error| format!("could not create streaming texture: {error}"))?;
        Ok(Self {
            canvas,
            texture,
            texture_width: max.0,
            texture_height: max.1,
            width: base.0,
            height: base.1,
            viewport,
            rgb565: Vec::new(),
        })
    }

    /// Uploads `pixels` and presents it, optionally with the pause overlay.
    pub fn present(
        &mut self,
        pixels: &[u32],
        stride: usize,
        width: u32,
        height: u32,
        paused: bool,
    ) -> Result<(), String> {
        if (width, height) != (self.width, self.height) {
            self.width = width;
            self.height = height;
            self.canvas
                .set_logical_size(width, height)
                .map_err(|error| format!("could not set logical size: {error}"))?;
            if !self.viewport.fullscreen() {
                self.canvas
                    .window_mut()
                    .set_size(
                        width * self.viewport.scale(),
                        height * self.viewport.scale(),
                    )
                    .map_err(|error| format!("could not resize window: {error}"))?;
            }
        }
        frame_to_rgb565(
            pixels,
            stride,
            usize::try_from(width).unwrap_or(0),
            usize::try_from(height).unwrap_or(0),
            usize::try_from(self.texture_width).unwrap_or(0),
            usize::try_from(self.texture_height).unwrap_or(0),
            &mut self.rgb565,
        );
        self.texture
            .update(
                None,
                &self.rgb565,
                usize::try_from(self.texture_width * 2).unwrap_or(0),
            )
            .map_err(|error| format!("could not update texture: {error}"))?;
        self.canvas.set_draw_color(Color::RGB(0, 0, 0));
        self.canvas.clear();
        self.canvas
            .copy(&self.texture, Some(Rect::new(0, 0, width, height)), None)
            .map_err(|error| format!("could not copy texture: {error}"))?;
        if paused {
            self.draw_pause_bars();
        }
        self.canvas.present();
        Ok(())
    }

    fn draw_pause_bars(&mut self) {
        self.canvas.set_blend_mode(BlendMode::Blend);
        self.canvas.set_draw_color(Color::RGBA(255, 255, 255, 200));
        let bar_width = (self.width / 12).max(2);
        let bar_height = (self.height / 3).max(4);
        let gap = bar_width;
        let top = (self.height - bar_height) / 2;
        let left = self.width / 2 - bar_width - gap / 2;
        let right = self.width / 2 + gap / 2;
        let _ = self
            .canvas
            .fill_rect(Rect::new(left as i32, top as i32, bar_width, bar_height));
        let _ = self
            .canvas
            .fill_rect(Rect::new(right as i32, top as i32, bar_width, bar_height));
        self.canvas.set_blend_mode(BlendMode::None);
    }

    /// Toggles `SDL_WINDOW_FULLSCREEN_DESKTOP`, like Ctrl+F in `sdl-events.c`.
    pub fn toggle_fullscreen(&mut self) {
        let target = if self.viewport.fullscreen() {
            FullscreenType::Off
        } else {
            FullscreenType::Desktop
        };
        if self.canvas.window_mut().set_fullscreen(target).is_ok() {
            self.viewport.toggle_fullscreen();
        }
    }

    #[must_use]
    pub const fn fullscreen(&self) -> bool {
        self.viewport.fullscreen()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_matches_the_graphics_parser() {
        assert_eq!(clamped_scale(0), 1);
        assert_eq!(clamped_scale(-3), 1);
        assert_eq!(clamped_scale(1), 1);
        assert_eq!(clamped_scale(8), 8);
        assert_eq!(clamped_scale(99), 8);
        assert_eq!(window_size((240, 160), 3), (720, 480));
        assert_eq!(window_size((160, 144), 1), (160, 144));
    }

    #[test]
    fn viewport_scales_and_toggles_fullscreen() {
        let mut viewport = Viewport::new(2, false);
        assert_eq!(viewport.scale(), 2);
        assert!(!viewport.fullscreen());
        assert_eq!(viewport.window_size((240, 160)), (480, 320));
        viewport.toggle_fullscreen();
        assert!(viewport.fullscreen());
        assert_eq!(viewport.window_size((240, 160)), (480, 320));
        viewport.toggle_fullscreen();
        assert!(!viewport.fullscreen());

        assert_eq!(Viewport::new(0, true).scale(), 1);
        assert_eq!(Viewport::new(-4, true).scale(), 1);
        assert_eq!(Viewport::new(9, true).scale(), 8);
    }
}
