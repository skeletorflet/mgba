//! OAM viewer (`Tools > OAM viewer…`).
//!
//! Decodes the sprite attribute table for both cores and renders the visible sprites into a
//! preview image. The GBA table is 128 8-byte entries at `0x07000000` (attribute 0/1/2 plus the
//! affine parameter bank at `+0x200`); the Game Boy table is 40 4-byte entries. Both previews are
//! drawn at their hardware screen size with a checkerboard behind transparent pixels.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::emulator::{Emulator, PlatformKind, VideoSnapshot};
use crate::video_view::Rendered;

/// How often the open viewer re-reads OAM and the palette.
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

const GBA_WIDTH: usize = 240;
const GBA_HEIGHT: usize = 160;
const GB_WIDTH: usize = 160;
const GB_HEIGHT: usize = 144;

/// `GBAVideoObjSizes`, indexed by `shape * 4 + size`.
const GBA_OBJ_SIZES: [[u16; 2]; 16] = [
    [8, 8],
    [16, 16],
    [32, 32],
    [64, 64],
    [16, 8],
    [32, 8],
    [32, 16],
    [64, 32],
    [8, 16],
    [8, 32],
    [16, 32],
    [32, 64],
    [0, 0],
    [0, 0],
    [0, 0],
    [0, 0],
];

/// One decoded sprite entry from either OAM table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OamEntry {
    /// Entry index (`0..=127` on GBA, `0..=39` on Game Boy).
    pub index: usize,
    /// X position as stored.
    pub x: i32,
    /// Y position as stored.
    pub y: i32,
    /// Base tile number.
    pub tile: usize,
    /// Decoded width in pixels.
    pub width: u16,
    /// Decoded height in pixels.
    pub height: u16,
    /// Palette bank (GBA 4bpp bank, Game Boy OBP/CGB palette).
    pub palette: usize,
    /// Priority (`0` draws in front).
    pub priority: u8,
    /// Whether the entry is affine/rotated and scaled.
    pub affine: bool,
    /// Affine parameter index (`0..=31`).
    pub affine_index: usize,
    /// Whether the sprite uses 256 colours / the CGB VRAM bank bit.
    pub color_256: bool,
    /// Whether the sprite is mirrored horizontally.
    pub hflip: bool,
    /// Whether the sprite is mirrored vertically.
    pub vflip: bool,
    /// Object mode or Game Boy attribute byte.
    pub mode: u8,
    /// Whether the hardware hides the entry.
    pub hidden: bool,
}

impl OamEntry {
    fn position(&self) -> String {
        format!("({}, {})", self.x, self.y)
    }

    fn size(&self) -> String {
        format!("{}x{}", self.width, self.height)
    }
}

/// Writes one halfword into a byte-oriented OAM snapshot.
fn set_oam16(oam: &mut [u8], index: usize, value: u16) {
    let offset = index * 2;
    if let Some(pair) = oam.get_mut(offset..offset + 2) {
        pair.copy_from_slice(&value.to_le_bytes());
    }
}

/// Decodes the loaded machine's sprite table.
#[must_use]
pub fn decode(snapshot: &VideoSnapshot) -> Vec<OamEntry> {
    match snapshot.platform {
        PlatformKind::Gba => decode_gba(snapshot),
        PlatformKind::Gb => decode_gb(snapshot),
    }
}

/// Decodes the 128-entry GBA OAM table.
#[must_use]
pub fn decode_gba(snapshot: &VideoSnapshot) -> Vec<OamEntry> {
    let mut entries = Vec::with_capacity(128);
    for index in 0..128 {
        let offset = index * 8;
        let Some(bytes) = snapshot.oam.get(offset..offset + 8) else {
            break;
        };
        let attr0 = u16::from_le_bytes([bytes[0], bytes[1]]);
        let attr1 = u16::from_le_bytes([bytes[2], bytes[3]]);
        let attr2 = u16::from_le_bytes([bytes[4], bytes[5]]);
        let affine = attr0 & 0x0100 != 0;
        let double_size = affine && attr0 & 0x0200 != 0;
        let disabled = !affine && attr0 & 0x0200 != 0;
        let shape = ((attr0 >> 14) & 3) as usize;
        let size = ((attr1 >> 14) & 3) as usize;
        let [width, height] = GBA_OBJ_SIZES[shape * 4 + size];
        let (width, height) = if double_size {
            (width * 2, height * 2)
        } else {
            (width, height)
        };
        let tile = (attr2 & 0x03FF) as usize;
        let priority = ((attr2 >> 10) & 3) as u8;
        let palette = ((attr2 >> 12) & 0xF) as usize;
        let color_256 = attr0 & 0x2000 != 0;
        let mode = ((attr0 >> 10) & 3) as u8;
        let affine_index = if affine {
            ((attr1 >> 9) & 0x1F) as usize
        } else {
            0
        };
        let y = (attr0 & 0xFF) as i32;
        let x = (attr1 & 0x1FF) as i32;
        entries.push(OamEntry {
            index,
            x,
            y,
            tile,
            width,
            height,
            palette,
            priority,
            affine,
            affine_index,
            color_256,
            hflip: attr1 & 0x1000 != 0,
            vflip: attr1 & 0x2000 != 0,
            mode,
            hidden: disabled || width == 0 || height == 0 || mode == 2 || y >= 160 || x >= 240,
        });
    }
    entries
}

/// Decodes the 40-entry Game Boy OAM table.
#[must_use]
pub fn decode_gb(snapshot: &VideoSnapshot) -> Vec<OamEntry> {
    let mut entries = Vec::with_capacity(40);
    for index in 0..40 {
        let offset = index * 4;
        let Some(bytes) = snapshot.oam.get(offset..offset + 4) else {
            break;
        };
        let y = i32::from(bytes[0]) - 16;
        let x = i32::from(bytes[1]) - 8;
        let tile = usize::from(bytes[2]);
        let attr = bytes[3];
        let palette = if snapshot.cgb {
            usize::from((attr >> 4) & 0x7)
        } else {
            usize::from((attr >> 4) & 1)
        };
        entries.push(OamEntry {
            index,
            x,
            y,
            tile,
            width: 8,
            height: 8,
            palette,
            priority: u8::from(attr & 0x80 != 0),
            affine: false,
            affine_index: 0,
            color_256: snapshot.cgb && attr & 0x08 != 0,
            hflip: attr & 0x20 != 0,
            vflip: attr & 0x40 != 0,
            mode: attr,
            hidden: bytes[0] == 0 || bytes[1] == 0 || y >= 160 || x >= 168,
        });
    }
    entries
}

/// Renders the visible sprites onto a screen-sized checkerboard.
#[must_use]
pub fn render(snapshot: &VideoSnapshot, zoom: usize) -> Rendered {
    let zoom = zoom.clamp(1, 4);
    match snapshot.platform {
        PlatformKind::Gba => render_gba(snapshot, zoom),
        PlatformKind::Gb => render_gb(snapshot, zoom),
    }
}

fn checkerboard(width: usize, height: usize, zoom: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; width * zoom * height * zoom * 4];
    for y in 0..height * zoom {
        for x in 0..width * zoom {
            let shade = if ((x / 8) + (y / 8)) % 2 == 0 {
                0x30
            } else {
                0x24
            };
            let offset = (y * width * zoom + x) * 4;
            rgba[offset..offset + 4].copy_from_slice(&[shade, shade, shade, 0xFF]);
        }
    }
    rgba
}

fn put_pixel(rgba: &mut [u8], width: usize, x: usize, y: usize, zoom: usize, color: [u8; 3]) {
    if x >= width {
        return;
    }
    for dy in 0..zoom {
        for dx in 0..zoom {
            let offset = ((y * zoom + dy) * width * zoom + x * zoom + dx) * 4;
            if let Some(pixel) = rgba.get_mut(offset..offset + 4) {
                pixel[0] = color[0];
                pixel[1] = color[1];
                pixel[2] = color[2];
                pixel[3] = 0xFF;
            }
        }
    }
}

fn gba_color(snapshot: &VideoSnapshot, index: usize) -> [u8; 3] {
    snapshot
        .palette
        .get(index)
        .map_or([0, 0, 0], |&value| crate::video_view::rgb555(value))
}

/// One GBA sprite pixel; the addressing follows the ported software renderer.
fn gba_sprite_pixel(snapshot: &VideoSnapshot, entry: &OamEntry, x: usize, y: usize) -> u8 {
    let x = if entry.hflip {
        usize::from(entry.width).saturating_sub(1 + x)
    } else {
        x
    };
    let y = if entry.vflip {
        usize::from(entry.height).saturating_sub(1 + y)
    } else {
        y
    };
    let one_dim = snapshot.io.first().is_some_and(|&dispcnt| {
        let lo = u16::from(dispcnt);
        lo & 0x40 != 0
    });
    let is_256 = entry.color_256;
    let mapping = one_dim;
    let align = usize::from(is_256 && !mapping);
    let char_base = (entry.tile & !align).wrapping_mul(0x20);
    let stride = if mapping {
        usize::from(entry.width) >> usize::from(!is_256)
    } else {
        0x80
    };
    let row_bytes = if is_256 { 8 } else { 4 };
    let x_base = if is_256 {
        (x & !7) * 8 + (x & 6)
    } else {
        (x & !7) * 4 + ((x >> 1) & 2)
    };
    let mask_lo = if mapping { 0x7FFE } else { 0x3FE };
    let mask_hi = if mapping { 0 } else { char_base & 0x7C00 };
    let y_base = (y & !7) * stride + (y & 7) * row_bytes + mask_hi;
    let address = 0x1_0000 + ((y_base + x_base + char_base) & mask_lo & 0x7FFE);
    let word = snapshot
        .vram
        .get(address..address + 2)
        .map_or(0, |pair| u16::from_le_bytes([pair[0], pair[1]]));
    if is_256 {
        (word >> ((x & 1) * 8)) as u8
    } else {
        ((word >> ((x & 3) * 4)) & 0xF) as u8
    }
}

fn render_gba(snapshot: &VideoSnapshot, zoom: usize) -> Rendered {
    let entries = decode_gba(snapshot);
    let width = GBA_WIDTH;
    let height = GBA_HEIGHT;
    let mut rgba = checkerboard(width, height, zoom);
    let mut order: Vec<&OamEntry> = entries.iter().filter(|entry| !entry.hidden).collect();
    // Draw the lowest-priority sprites first; equal priorities use reverse OAM order.
    order.sort_by_key(|entry| {
        (
            std::cmp::Reverse(entry.priority),
            std::cmp::Reverse(entry.index),
        )
    });
    for entry in order {
        for y in 0..usize::from(entry.height) {
            for x in 0..usize::from(entry.width) {
                let pixel = gba_sprite_pixel(snapshot, entry, x, y);
                if pixel == 0 {
                    continue;
                }
                let palette_index = if entry.color_256 {
                    usize::from(pixel)
                } else {
                    entry.palette * 16 + usize::from(pixel)
                };
                let screen_x = entry.x + x as i32;
                let screen_y = entry.y + y as i32;
                if screen_x < 0 || screen_y < 0 {
                    continue;
                }
                put_pixel(
                    &mut rgba,
                    width,
                    screen_x as usize,
                    screen_y as usize,
                    zoom,
                    gba_color(snapshot, palette_index),
                );
            }
        }
    }
    Rendered {
        width: (width * zoom) as u32,
        height: (height * zoom) as u32,
        rgba,
    }
}

fn gb_color(snapshot: &VideoSnapshot, palette: usize, index: u8) -> [u8; 3] {
    let base = if snapshot.cgb { palette * 4 } else { 0 };
    snapshot
        .palette
        .get(base + usize::from(index))
        .map_or([0, 0, 0], |&value| crate::video_view::rgb555(value))
}

fn render_gb(snapshot: &VideoSnapshot, zoom: usize) -> Rendered {
    let entries = decode_gb(snapshot);
    let width = GB_WIDTH;
    let height = GB_HEIGHT;
    let mut rgba = checkerboard(width, height, zoom);
    let mut order: Vec<&OamEntry> = entries.iter().filter(|entry| !entry.hidden).collect();
    // Lower X wins among equal priorities; otherwise reverse OAM order.
    order.sort_by_key(|entry| {
        (
            std::cmp::Reverse(entry.priority),
            std::cmp::Reverse(entry.x),
            std::cmp::Reverse(entry.index),
        )
    });
    for entry in order {
        let bank = if snapshot.cgb && entry.color_256 {
            0x2000
        } else {
            0
        };
        let tile_address = bank + entry.tile * 16;
        for y in 0..8usize {
            let source_y = if entry.vflip { 7 - y } else { y };
            let low = snapshot
                .vram
                .get(tile_address + source_y * 2)
                .copied()
                .unwrap_or(0);
            let high = snapshot
                .vram
                .get(tile_address + source_y * 2 + 1)
                .copied()
                .unwrap_or(0);
            for x in 0..8usize {
                let source_x = if entry.hflip { 7 - x } else { x };
                let bit = 7 - source_x;
                let index = ((low >> bit) & 1) | (((high >> bit) & 1) << 1);
                if index == 0 {
                    continue;
                }
                let screen_x = entry.x + x as i32;
                let screen_y = entry.y + y as i32;
                if screen_x < 0 || screen_y < 0 {
                    continue;
                }
                put_pixel(
                    &mut rgba,
                    width,
                    screen_x as usize,
                    screen_y as usize,
                    zoom,
                    gb_color(snapshot, entry.palette, index),
                );
            }
        }
    }
    Rendered {
        width: (width * zoom) as u32,
        height: (height * zoom) as u32,
        rgba,
    }
}

/// `Tools > OAM viewer…`.
#[derive(Default)]
pub struct OamViewer {
    /// Whether the window is open.
    pub open: bool,
    zoom: usize,
    snapshot: Option<VideoSnapshot>,
    fetched: Option<Instant>,
    entries: Vec<OamEntry>,
    rendered: Option<Rendered>,
    texture: Option<egui::TextureHandle>,
    status: String,
}

impl OamViewer {
    fn refresh(&mut self, snapshot: VideoSnapshot) {
        self.entries = decode(&snapshot);
        let zoom = self.zoom.clamp(1, 4);
        self.rendered = Some(render(&snapshot, zoom));
        self.texture = None;
        self.status = format!(
            "{} entries, {} visible",
            self.entries.len(),
            self.entries.iter().filter(|entry| !entry.hidden).count()
        );
        self.snapshot = Some(snapshot);
        self.fetched = Some(Instant::now());
    }

    /// Draws the window.
    pub fn window(&mut self, ctx: &egui::Context, emulator: Option<&Rc<RefCell<Emulator>>>) {
        if !self.open {
            return;
        }
        let due = self
            .fetched
            .is_none_or(|fetched| fetched.elapsed() >= REFRESH_INTERVAL);
        if due
            && let Some(mut emulator) = emulator.and_then(|emulator| emulator.try_borrow_mut().ok())
            && let Some(snapshot) = emulator.video_snapshot()
        {
            self.refresh(snapshot);
        }
        let mut open = self.open;
        egui::Window::new("OAM viewer")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                if self.snapshot.is_none() {
                    ui.label("Open a ROM to decode its sprite table.");
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label(&self.status);
                    let mut zoom = self.zoom;
                    if ui
                        .add(egui::Slider::new(&mut zoom, 1..=4).text("Zoom"))
                        .changed()
                    {
                        self.zoom = zoom;
                        if let Some(snapshot) = self.snapshot.as_ref() {
                            self.rendered = Some(render(snapshot, zoom));
                            self.texture = None;
                        }
                    }
                    if ui.button("Save PNG…").clicked()
                        && let Some(rendered) = self.rendered.as_ref()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("PNG image", &["png"])
                            .set_file_name("oam.png")
                            .save_file()
                    {
                        self.status = match save_png(rendered, &path) {
                            Ok(()) => format!("wrote {}", path.display()),
                            Err(message) => message,
                        };
                    }
                });
                if let Some(rendered) = self.rendered.as_ref() {
                    if self.texture.is_none() {
                        self.texture = Some(ctx.load_texture(
                            "oam-preview",
                            rendered.color_image(),
                            egui::TextureOptions::NEAREST,
                        ));
                    }
                    if let Some(texture) = self.texture.as_ref() {
                        ui.add(
                            egui::Image::new(texture)
                                .max_size(egui::vec2(rendered.width as f32, rendered.height as f32))
                                .texture_options(egui::TextureOptions::NEAREST),
                        );
                    }
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        egui::Grid::new("oam-table")
                            .num_columns(8)
                            .striped(true)
                            .show(ui, |ui| {
                                for label in
                                    ["#", "Pos", "Size", "Tile", "Pal", "Prio", "Affine", "Mode"]
                                {
                                    ui.strong(label);
                                }
                                ui.end_row();
                                for entry in &self.entries {
                                    let text = |value: String| {
                                        if entry.hidden {
                                            egui::RichText::new(value).weak()
                                        } else {
                                            egui::RichText::new(value)
                                        }
                                    };
                                    ui.label(text(entry.index.to_string()));
                                    ui.label(text(entry.position()));
                                    ui.label(text(entry.size()));
                                    ui.label(text(format!("0x{:03X}", entry.tile)));
                                    ui.label(text(format!("{}", entry.palette)));
                                    ui.label(text(format!("{}", entry.priority)));
                                    ui.label(text(if entry.affine {
                                        format!("yes (matrix {})", entry.affine_index)
                                    } else {
                                        "no".to_owned()
                                    }));
                                    ui.label(text(format!(
                                        "{}{}",
                                        entry.mode,
                                        if entry.color_256 { ", 256c" } else { "" }
                                    )));
                                    ui.end_row();
                                }
                            });
                    });
                if let Some(snapshot) = self.snapshot.as_ref() {
                    ui.small(match snapshot.platform {
                        PlatformKind::Gba => "Game Boy Advance OAM: 128 entries at 0x07000000.",
                        PlatformKind::Gb => {
                            "Game Boy OAM: 40 entries; CGB palette bank shown in Pal."
                        }
                    });
                }
                ui.small("Affine sprites are previewed unrotated.");
            });
        self.open = open;
    }
}

fn save_png(rendered: &Rendered, path: &Path) -> Result<(), String> {
    rendered.save_png(path)
}

/// Smoke check: decode synthetic GBA and Game Boy OAM, render and export the preview.
pub fn smoke() -> Result<(), String> {
    let mut gba = VideoSnapshot {
        platform: PlatformKind::Gba,
        vram: vec![0; 0x18000],
        palette: vec![0x7FFF, 0x001F, 0x03E0, 0x7C00],
        io: vec![0x40, 0x00, 0, 0],
        cgb: false,
        oam: vec![0; 0x400],
    };
    // Sprite 0: 16x16 at (40, 30), tile 0, palette 1, priority 2, normal.
    set_oam16(&mut gba.oam, 0, 30); // attr0: y, square shape
    set_oam16(&mut gba.oam, 1, 40 | 0x4000); // attr1: x, size 1 (16x16)
    set_oam16(&mut gba.oam, 2, 0x0800 | 0x1000); // attr2: priority 2, palette 1
    // Fill tile 0 with colour index 1 so the sprite is visible.
    gba.vram[0x10000..0x10020].fill(0x11);
    let entries = decode(&gba);
    if entries.len() != 128 {
        return Err(format!("decoded {} GBA OAM entries", entries.len()));
    }
    if entries[0].width != 16 || entries[0].height != 16 || entries[0].priority != 2 {
        return Err(format!("GBA OAM entry 0 decoded as {:?}", entries[0]));
    }
    let rendered = render(&gba, 1);
    if rendered.width != 240 || rendered.height != 160 {
        return Err("the GBA OAM preview has the wrong size".to_owned());
    }
    let path = std::env::temp_dir().join(format!("mgba-ui-oam-gba-{}.png", std::process::id()));
    rendered.save_png(&path)?;
    let _ = std::fs::remove_file(&path);

    let mut gb = VideoSnapshot {
        platform: PlatformKind::Gb,
        vram: vec![0; 0x4000],
        palette: vec![
            0x7FFF, 0x56B5, 0x294A, 0x0000, 0x7FFF, 0x001F, 0x03E0, 0x7C00,
        ],
        io: vec![0; 0x80],
        cgb: true,
        oam: vec![0; 0xA0],
    };
    gb.oam[0] = 16 + 20;
    gb.oam[1] = 8 + 30;
    gb.oam[2] = 0;
    gb.oam[3] = 0;
    for byte in &mut gb.vram[0..16] {
        *byte = 0x80;
    }
    let entries = decode(&gb);
    if entries.len() != 40 || entries[0].width != 8 || entries[0].x != 30 || entries[0].y != 20 {
        return Err(format!("Game Boy OAM entry 0 decoded as {:?}", entries[0]));
    }
    let rendered = render(&gb, 2);
    if rendered.width != 320 || rendered.height != 288 {
        return Err("the Game Boy OAM preview has the wrong size".to_owned());
    }
    let path = std::env::temp_dir().join(format!("mgba-ui-oam-gb-{}.png", std::process::id()));
    rendered.save_png(&path)?;
    let _ = std::fs::remove_file(&path);
    println!("OAM: 128 GBA entries, 40 Game Boy entries, previews and PNG export ok");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gba_snapshot() -> VideoSnapshot {
        VideoSnapshot {
            platform: PlatformKind::Gba,
            vram: vec![0; 0x18000],
            palette: vec![0x7FFF; 256],
            io: vec![0; 0x400],
            cgb: false,
            oam: vec![0; 0x400],
        }
    }

    #[test]
    fn decodes_gba_attributes() {
        let mut snapshot = gba_snapshot();
        set_oam16(&mut snapshot.oam, 0, 10 | 0x0200 | 0x2000 | 0x8000); // disabled, 256c, vertical
        set_oam16(&mut snapshot.oam, 1, 20); // size 0, no flips
        set_oam16(&mut snapshot.oam, 2, 0xEE34); // palette 14, priority 3, tile 0x234
        let entries = decode_gba(&snapshot);
        assert_eq!(entries.len(), 128);
        let entry = &entries[0];
        assert_eq!((entry.x, entry.y), (20, 10));
        assert_eq!((entry.width, entry.height), (8, 16));
        assert_eq!(entry.tile, 0x234);
        assert_eq!(entry.palette, 14);
        assert_eq!(entry.priority, 3);
        assert!(entry.color_256);
        assert!(entry.hidden);
    }

    #[test]
    fn decodes_gb_entries() {
        let mut snapshot = gba_snapshot();
        snapshot.platform = PlatformKind::Gb;
        snapshot.cgb = true;
        snapshot.oam.resize(0xA0, 0);
        snapshot.oam[0] = 16 + 8;
        snapshot.oam[1] = 8 + 12;
        snapshot.oam[2] = 5;
        snapshot.oam[3] = 0xD0; // palette 5, priority, x/y flip
        let entries = decode_gb(&snapshot);
        assert_eq!(entries.len(), 40);
        let entry = &entries[0];
        assert_eq!((entry.x, entry.y), (12, 8));
        assert_eq!(entry.tile, 5);
        assert_eq!(entry.palette, 5);
        assert_eq!(entry.priority, 1);
        assert_eq!(entry.mode, 0xD0);
    }

    #[test]
    fn renders_both_platforms() {
        let mut snapshot = gba_snapshot();
        snapshot.oam[0..8].fill(0);
        assert_eq!(render(&snapshot, 1).width, 240);
        snapshot.platform = PlatformKind::Gb;
        snapshot.oam.resize(0xA0, 0);
        assert_eq!(render(&snapshot, 1).width, 160);
    }
}
