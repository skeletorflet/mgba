//! The raster painter from `src/util/image.c`: rectangles, lines, circles and masks.

use crate::font::{Alignment, Font};
use crate::format::{ColorFormat, convert_color, mix_argb8, multiply_argb8};
use crate::geometry::{Rectangle, intersection};
use crate::image::{Image, composite_bounds};

/// Draws into a backing image, matching `struct mPainter`.
pub struct Painter<'a> {
    backing: &'a mut Image,
    pub font: Option<&'a Font>,
    pub blend: bool,
    pub fill: bool,
    pub stroke_width: u32,
    pub stroke_color: u32,
    pub fill_color: u32,
}

impl<'a> Painter<'a> {
    /// Initializes a painter over `backing`, mirroring `mPainterInit`.
    pub fn new(backing: &'a mut Image) -> Self {
        Self {
            backing,
            font: None,
            blend: false,
            fill: false,
            stroke_width: 0,
            stroke_color: 0,
            fill_color: 0,
        }
    }

    pub fn backing(&self) -> &Image {
        self.backing
    }

    pub fn backing_mut(&mut self) -> &mut Image {
        self.backing
    }

    fn draw_pixel(&mut self, x: i64, y: i64, color: u32) {
        if x < 0
            || y < 0
            || x >= i64::from(self.backing.width())
            || y >= i64::from(self.backing.height())
        {
            return;
        }
        let (x, y) = (x as u32, y as u32);
        let color = if self.blend {
            mix_argb8(self.stroke_color, self.backing.get_pixel(x, y))
        } else {
            color
        };
        self.backing.set_pixel(x, y, color);
    }

    fn fill_rectangle(&mut self, x: i32, y: i32, width: i32, height: i32) {
        let mut src_rect = Rectangle::new(x, y, width, height);
        let dst_rect = Rectangle::new(
            0,
            0,
            self.backing.width() as i32,
            self.backing.height() as i32,
        );
        if !intersection(&mut src_rect, &dst_rect) {
            return;
        }
        let dst_start_x = if x < 0 { 0 } else { src_rect.x };
        let dst_start_y = if y < 0 { 0 } else { src_rect.y };

        if !self.blend || self.fill_color >= 0xFF00_0000 {
            let color = convert_color(self.fill_color, ColorFormat::Argb8, self.backing.format());
            for row in 0..src_rect.height as u32 {
                for column in 0..src_rect.width as u32 {
                    self.backing.set_pixel_raw(
                        (dst_start_x + column as i32) as u32,
                        (dst_start_y + row as i32) as u32,
                        color,
                    );
                }
            }
        } else {
            for row in 0..src_rect.height as u32 {
                for column in 0..src_rect.width as u32 {
                    let dest_x = (dst_start_x + column as i32) as u32;
                    let dest_y = (dst_start_y + row as i32) as u32;
                    let color = self.backing.get_pixel_raw(dest_x, dest_y);
                    let color = convert_color(color, self.backing.format(), ColorFormat::Argb8);
                    let color = mix_argb8(self.fill_color, color);
                    let color = convert_color(color, ColorFormat::Argb8, self.backing.format());
                    self.backing.set_pixel_raw(dest_x, dest_y, color);
                }
            }
        }
    }

    fn stroke_rectangle(&mut self, x: i32, y: i32, width: i32, height: i32) {
        let fill_color = self.fill_color;
        self.fill_color = self.stroke_color;
        if width < 0 || height < 0 {
            return;
        }
        if (width as u32) <= self.stroke_width.saturating_mul(2)
            || (height as u32) <= self.stroke_width.saturating_mul(2)
        {
            self.fill_rectangle(x, y, width, height);
        } else {
            let lr = (i64::from(height) - i64::from(self.stroke_width)) as i32;
            let tb = (i64::from(width) - i64::from(self.stroke_width)) as i32;
            let stroke = self.stroke_width as i32;
            // Top, top-left corner.
            self.fill_rectangle(x, y, tb, stroke);
            // Left, bottom-left corner.
            self.fill_rectangle(x, y + stroke, stroke, lr);
            // Bottom, bottom-right corner.
            self.fill_rectangle(x + stroke, y + height - stroke, tb, stroke);
            // Right, top-right corner.
            self.fill_rectangle(x + width - stroke, y, stroke, lr);
        }
        self.fill_color = fill_color;
    }

    /// Draws a filled and/or stroked rectangle, mirroring `mPainterDrawRectangle`.
    pub fn draw_rectangle(&mut self, x: i32, y: i32, width: i32, height: i32) {
        let stroke = i64::from(self.stroke_width);
        let interior_w = i64::from(width) - stroke * 2;
        let interior_h = i64::from(height) - stroke * 2;
        if self.fill && interior_w > 0 && interior_h > 0 {
            self.fill_rectangle(
                x + stroke as i32,
                y + stroke as i32,
                interior_w as i32,
                interior_h as i32,
            );
        }
        if self.stroke_width != 0 {
            self.stroke_rectangle(x, y, width, height);
        }
    }

    /// Draws a Bresenham line of the configured stroke width, mirroring `mPainterDrawLine`.
    pub fn draw_line(&mut self, x1: i32, y1: i32, x2: i32, y2: i32) {
        if self.stroke_width == 0 {
            return;
        }
        let mut dx = i64::from(x2) - i64::from(x1);
        let mut dy = i64::from(y2) - i64::from(y1);
        let mut xi = 1i64;
        let mut yi = 1i64;
        let mx = dx.abs();
        let my = dy.abs();
        if dx < 0 {
            xi = -1;
            dx = -dx;
        }
        if dy < 0 {
            yi = -1;
            dy = -dy;
        }
        let stroke = self.stroke_width as i64;
        let color = self.stroke_color;
        if mx > my {
            let mut residual = 2 * dy - dx;
            let mut y = i64::from(y1);
            let mut x = i64::from(x1);
            while x != i64::from(x2) + xi {
                for i in 0..stroke {
                    self.draw_pixel(x, y - stroke / 2 + i, color);
                }
                if residual > 0 {
                    y += yi;
                    residual -= 2 * dx;
                }
                residual += 2 * dy;
                x += xi;
            }
        } else {
            let mut residual = 2 * dx - dy;
            let mut x = i64::from(x1);
            let mut y = i64::from(y1);
            while y != i64::from(y2) + yi {
                for i in 0..stroke {
                    self.draw_pixel(x - stroke / 2 + i, y, color);
                }
                if residual > 0 {
                    x += xi;
                    residual -= 2 * dy;
                }
                residual += 2 * dx;
                y += yi;
            }
        }
    }

    fn draw_circle_octants(
        &mut self,
        x: i64,
        y: i64,
        offx: i64,
        offy: i64,
        offset: i64,
        color: u32,
    ) {
        self.draw_pixel(x + offy - offset, y + offx - offset, color);
        self.draw_pixel(x - offy, y + offx - offset, color);
        self.draw_pixel(x + offy - offset, y - offx, color);
        self.draw_pixel(x - offy, y - offx, color);
        if offx < offy {
            self.draw_pixel(x + offx - offset, y + offy - offset, color);
            self.draw_pixel(x - offx, y + offy - offset, color);
            self.draw_pixel(x + offx - offset, y - offy, color);
            self.draw_pixel(x - offx, y - offy, color);
        }
    }

    fn draw_circle_2x2(&mut self, x: i64, y: i64, color: u32) {
        self.draw_pixel(x, y, color);
        self.draw_pixel(x - 1, y, color);
        self.draw_pixel(x, y - 1, color);
        self.draw_pixel(x - 1, y - 1, color);
    }

    /// Draws a circle of `diameter`, mirroring `mPainterDrawCircle`.
    pub fn draw_circle(&mut self, x: i32, y: i32, diameter: i32) {
        if diameter < 1 {
            return;
        }
        let (cx, cy) = (i64::from(x), i64::from(y));
        let radius = i64::from(diameter / 2);
        let offset = i64::from((diameter ^ 1) & 1);
        let mut stroke = i64::from(self.stroke_width as i32);
        if stroke > radius {
            stroke = radius;
            if offset == 0 {
                // Draw center dot as stroke.
                self.draw_pixel(cx + radius, cy + radius, self.stroke_color);
            }
        } else if offset == 0 && self.fill {
            self.draw_pixel(cx + radius, cy + radius, self.fill_color);
        }

        let mut dx = 1i64;
        let mut residual0 = 1 - radius;
        let mut dy0 = -2 * radius;
        let mut offx = 0i64;
        let mut y0 = radius;
        let mut residual1 = 1 - radius + stroke;
        let mut dy1 = -2 * (radius - stroke);
        let mut y1 = radius - stroke;

        if offset == 0 {
            // Draw central axes.
            for i in 0..stroke {
                self.draw_pixel(cx + radius, cy + radius * 2 - i, self.stroke_color);
                self.draw_pixel(cx + radius, cy + i, self.stroke_color);
                self.draw_pixel(cx + radius * 2 - i, cy + radius, self.stroke_color);
                self.draw_pixel(cx + i, cy + radius, self.stroke_color);
            }
            if self.fill {
                for i in 1..y1 + 1 {
                    self.draw_pixel(cx + radius, cy + radius - i, self.fill_color);
                    self.draw_pixel(cx + radius, cy + radius + i, self.fill_color);
                    self.draw_pixel(cx + radius - i, cy + radius, self.fill_color);
                    self.draw_pixel(cx + radius + i, cy + radius, self.fill_color);
                }
            }
        }

        while offx < y0 {
            if residual0 >= 0 {
                y0 -= 1;
                dy0 += 2;
                residual0 += dy0;
            }
            if residual1 >= 0 {
                y1 -= 1;
                dy1 += 2;
                residual1 += dy1;
            }
            offx += 1;
            dx += 2;
            residual0 += dx;
            residual1 += dx;
            if stroke != 0 {
                // Fill.
                if self.fill {
                    if offx == 1 && y1 == 0 && offset != 0 {
                        // Special case for diameter-2 fill.
                        self.draw_circle_2x2(cx + radius, cy + radius, self.fill_color);
                    } else {
                        for offy in 0..y1 + 1 {
                            if offx > offy {
                                continue;
                            }
                            self.draw_circle_octants(
                                cx + radius,
                                cy + radius,
                                offx,
                                offy,
                                offset,
                                self.fill_color,
                            );
                        }
                    }
                }
                // Stroke.
                if radius == 1 && offset != 0 {
                    // Special case for diameter-2 stroke.
                    self.draw_circle_2x2(cx + radius, cy + radius, self.stroke_color);
                } else {
                    for offy in y1 + 1..y0 + 1 {
                        if offx == 1 && offy == 1 && y1 == 0 && offset != 0 {
                            // Special case for diameter-2 inner fill.
                            continue;
                        }
                        if offx > offy {
                            continue;
                        }
                        self.draw_circle_octants(
                            cx + radius,
                            cy + radius,
                            offx,
                            offy,
                            offset,
                            self.stroke_color,
                        );
                    }
                }
            } else if self.fill {
                if offx == 1 && y0 == 0 && offset != 0 {
                    // Special case for diameter-2 fill.
                    self.draw_circle_2x2(cx, cy, self.fill_color);
                } else {
                    for offy in 0..y0 + 1 {
                        if offx > offy {
                            continue;
                        }
                        self.draw_circle_octants(
                            cx + radius,
                            cy + radius,
                            offx,
                            offy,
                            offset,
                            self.fill_color,
                        );
                    }
                }
            }
        }
    }

    /// Paints `mask` at `(x, y)`, mirroring `mPainterDrawMask`.
    ///
    /// `L8` masks use their byte as alpha (white RGB); any other format is converted to ARGB8
    /// first. No-op unless the painter is filling.
    pub fn draw_mask(&mut self, mask: &Image, x: i32, y: i32) {
        if !self.fill {
            return;
        }
        let Some(bounds) = composite_bounds(mask, self.backing, x, y) else {
            return;
        };
        for row in 0..bounds.src_rect.height as u32 {
            for column in 0..bounds.src_rect.width as u32 {
                let dest_x = (bounds.dst_start_x + column as i32) as u32;
                let dest_y = (bounds.dst_start_y + row as i32) as u32;
                let mut color = mask.get_pixel_raw(
                    (bounds.src_start_x + column as i32) as u32,
                    (bounds.src_start_y + row as i32) as u32,
                );
                if mask.format() != ColorFormat::L8 {
                    color = convert_color(color, mask.format(), ColorFormat::Argb8);
                } else {
                    color <<= 24;
                    color |= 0x00FF_FFFF;
                }
                color = multiply_argb8(self.fill_color, color);
                if self.blend || self.fill_color < 0xFF00_0000 {
                    let current = self.backing.get_pixel_raw(dest_x, dest_y);
                    let current = convert_color(current, self.backing.format(), ColorFormat::Argb8);
                    color = mix_argb8(color, current);
                }
                let color = convert_color(color, ColorFormat::Argb8, self.backing.format());
                self.backing.set_pixel_raw(dest_x, dest_y, color);
            }
        }
    }

    /// Draws text using the painter's font, mirroring `mPainterDrawText`.
    ///
    /// Coordinates are in pixels; alignment selects the horizontal and vertical anchor. No-op when
    /// no font is attached.
    pub fn draw_text(&mut self, text: &str, x: i32, y: i32, alignment: Alignment) {
        self.font_draw_text(text, x, y, alignment);
    }
}
