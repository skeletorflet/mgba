//! Palette, tile and map viewers over the cores' video memory.
//!
//! The decoded assets come from [`VideoSnapshot`] so the windows do not need to borrow the
//! emulator while they paint. PNG export goes through the ported `util-image` encoder, the same
//! path the Qt frontend uses for its asset views.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui;
use util_image::{ColorFormat, Image};

use crate::emulator::{Emulator, PlatformKind, VideoSnapshot};

/// How often the open viewers re-read VRAM and the palette while the machine runs.
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

/// The layout and pixels of one decoded asset image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Tightly packed RGBA8 rows.
    pub rgba: Vec<u8>,
}

impl Rendered {
    /// Wraps the pixels in the ported image type for PNG encoding.
    #[must_use]
    pub fn to_image(&self) -> Option<Image> {
        Image::from_const_buffer(
            self.width,
            self.height,
            self.width,
            ColorFormat::Rgba8,
            &self.rgba,
        )
    }

    /// Saves the image as PNG.
    pub fn save_png(&self, path: &Path) -> Result<(), String> {
        let image = self
            .to_image()
            .ok_or_else(|| "cannot build the image buffer".to_owned())?;
        if image.save(path, "png") {
            Ok(())
        } else {
            Err(format!("cannot write {}", path.display()))
        }
    }

    /// Uploads the image as an egui texture.
    #[must_use]
    pub fn color_image(&self) -> egui::ColorImage {
        egui::ColorImage::from_rgba_unmultiplied(
            [self.width as usize, self.height as usize],
            &self.rgba,
        )
    }
}

/// Converts a core RGB555 entry to sRGB bytes.
#[must_use]
pub fn rgb555(value: u16) -> [u8; 3] {
    let expand = |bits: u16| {
        let five = (bits & 0x1F) as u8;
        (five << 3) | (five >> 2)
    };
    [expand(value), expand(value >> 5), expand(value >> 10)]
}

/// Formats a core palette entry as `#RRGGBB`.
#[must_use]
pub fn hex_color(value: u16) -> String {
    let [r, g, b] = rgb555(value);
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Decodes one 4bpp or 8bpp Game Boy Advance tile into palette indices.
///
/// The returned array is row-major, eight pixels per row. Out-of-range tiles are black.
#[must_use]
pub fn decode_tile(bytes: &[u8], index: usize, bpp: u8) -> [u8; 64] {
    let mut pixels = [0u8; 64];
    if bpp == 8 {
        let start = index * 64;
        for (row, chunk) in bytes
            .get(start..start + 64)
            .unwrap_or_default()
            .as_chunks::<8>()
            .0
            .iter()
            .take(8)
            .enumerate()
        {
            pixels[row * 8..row * 8 + 8].copy_from_slice(chunk);
        }
        return pixels;
    }
    let start = index * 32;
    for row in 0..8 {
        let Some(line) = bytes.get(start + row * 4..start + row * 4 + 4) else {
            break;
        };
        for (column, byte) in line.iter().enumerate() {
            pixels[row * 8 + column * 2] = byte & 0x0F;
            pixels[row * 8 + column * 2 + 1] = byte >> 4;
        }
    }
    pixels
}

/// Decodes one 2bpp Game Boy tile into palette indices.
#[must_use]
pub fn decode_tile_gb(bytes: &[u8], index: usize) -> [u8; 64] {
    let mut pixels = [0u8; 64];
    let start = index * 16;
    for row in 0..8 {
        let low = bytes.get(start + row * 2).copied().unwrap_or(0);
        let high = bytes.get(start + row * 2 + 1).copied().unwrap_or(0);
        for column in 0..8 {
            let bit = 7 - column;
            pixels[row * 8 + column] = ((low >> bit) & 1) | (((high >> bit) & 1) << 1);
        }
    }
    pixels
}

fn set_pixel(rgba: &mut [u8], width: u32, x: u32, y: u32, color: [u8; 3], zoom: usize) {
    let zoom = zoom.max(1) as u32;
    let base_x = x * zoom;
    let base_y = y * zoom;
    for dy in 0..zoom {
        for dx in 0..zoom {
            let px = base_x + dx;
            let py = base_y + dy;
            let offset = ((py * width + px) * 4) as usize;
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
        .map_or([0, 0, 0], |&value| rgb555(value))
}

fn gb_color(snapshot: &VideoSnapshot, index: usize) -> [u8; 3] {
    snapshot
        .palette
        .get(index)
        .map_or([0, 0, 0], |&value| rgb555(value))
}

/// Renders a tile sheet from a snapshot.
///
/// `bpp` is 4 or 8 for Game Boy Advance tiles and 2 for Game Boy tiles. `bank` selects the
/// 16-color palette bank for 4bpp tiles or the four-shade palette for Game Boy tiles.
#[must_use]
pub fn render_tiles(
    snapshot: &VideoSnapshot,
    bpp: u8,
    bank: usize,
    first: usize,
    count: usize,
    zoom: usize,
) -> Rendered {
    let zoom = zoom.clamp(1, 4);
    let count = count.max(1);
    let columns = 16u32;
    let rows = (count as u32).div_ceil(columns);
    let tile = 8 * zoom as u32;
    let width = columns * tile;
    let height = rows * tile;
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for slot in 0..count {
        let index = first + slot;
        let pixels = match snapshot.platform {
            PlatformKind::Gb => decode_tile_gb(&snapshot.vram, index),
            PlatformKind::Gba => decode_tile(&snapshot.vram, index, if bpp == 8 { 8 } else { 4 }),
        };
        let origin_x = (slot as u32 % columns) * 8;
        let origin_y = (slot as u32 / columns) * 8;
        for y in 0..8 {
            for x in 0..8 {
                let value = usize::from(pixels[y * 8 + x]);
                let palette_index = match snapshot.platform {
                    PlatformKind::Gb => bank * 4 + (value & 3),
                    PlatformKind::Gba if bpp == 8 => value,
                    PlatformKind::Gba => bank * 16 + (value & 0x0F),
                };
                let color = match snapshot.platform {
                    PlatformKind::Gb => gb_color(snapshot, palette_index),
                    PlatformKind::Gba => gba_color(snapshot, palette_index),
                };
                set_pixel(
                    &mut rgba,
                    width,
                    origin_x + x as u32,
                    origin_y + y as u32,
                    color,
                    zoom,
                );
            }
        }
    }
    Rendered {
        width,
        height,
        rgba,
    }
}

fn io16(snapshot: &VideoSnapshot, offset: usize) -> u16 {
    snapshot
        .io
        .get(offset..offset + 2)
        .map_or(0, |bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn gba_bg_size(size: u16) -> (u32, u32) {
    match size & 3 {
        0 => (32, 32),
        1 => (64, 32),
        2 => (32, 64),
        _ => (64, 64),
    }
}

/// Renders a Game Boy Advance background layer.
///
/// Modes 0 and 1 expose their text backgrounds; the affine layers of modes 1–5 are rejected
/// because their matrix parameters are not decoded here.
pub fn render_gba_map(
    snapshot: &VideoSnapshot,
    layer: usize,
    zoom: usize,
) -> Result<Rendered, String> {
    let dispcnt = io16(snapshot, 0);
    let mode = dispcnt & 7;
    let bg = io16(snapshot, 0x08 + layer * 2);
    if mode >= 2 || (mode == 1 && layer >= 2) {
        return Err("affine backgrounds are not decoded; select BG0 or BG1".to_owned());
    }
    let (tiles_x, tiles_y) = gba_bg_size(bg >> 14);
    let zoom = zoom.clamp(1, 4);
    let width = tiles_x * 8 * zoom as u32;
    let height = tiles_y * 8 * zoom as u32;
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    let map_base = usize::from((bg >> 8) & 0x1F) * 0x800;
    let char_base = usize::from((bg >> 2) & 0x3) * 0x4000;
    let eight_bpp = bg & 0x80 != 0;
    let blocks_wide = tiles_x / 32;
    for tile_y in 0..tiles_y {
        for tile_x in 0..tiles_x {
            let block = tile_y / 32 * blocks_wide + tile_x / 32;
            let entry_offset =
                map_base + (block * 1024 + (tile_y % 32) * 32 + (tile_x % 32)) as usize * 2;
            let entry = snapshot
                .vram
                .get(entry_offset..entry_offset + 2)
                .map_or(0, |bytes| u16::from_le_bytes([bytes[0], bytes[1]]));
            let index = usize::from(entry & 0x3FF);
            let hflip = entry & 0x400 != 0;
            let vflip = entry & 0x800 != 0;
            let palette = usize::from((entry >> 12) & 0xF);
            let pixels = decode_tile(
                &snapshot.vram[char_base.min(snapshot.vram.len())..],
                index,
                if eight_bpp { 8 } else { 4 },
            );
            for y in 0..8usize {
                for x in 0..8usize {
                    let source_x = if hflip { 7 - x } else { x };
                    let source_y = if vflip { 7 - y } else { y };
                    let value = usize::from(pixels[source_y * 8 + source_x]);
                    let palette_index = if eight_bpp {
                        value
                    } else {
                        palette * 16 + value
                    };
                    let color = gba_color(snapshot, palette_index);
                    set_pixel(
                        &mut rgba,
                        width,
                        tile_x * 8 + x as u32,
                        tile_y * 8 + y as u32,
                        color,
                        zoom,
                    );
                }
            }
        }
    }
    Ok(Rendered {
        width,
        height,
        rgba,
    })
}

/// Renders the Game Boy background map (256×256 pixels).
pub fn render_gb_map(snapshot: &VideoSnapshot, zoom: usize) -> Rendered {
    let lcdc = snapshot.io.get(0x40).copied().unwrap_or(0);
    let map_base = if lcdc & 0x08 != 0 { 0x1C00 } else { 0x1800 };
    let zoom = zoom.clamp(1, 4);
    let width = 256 * zoom as u32;
    let height = 256 * zoom as u32;
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for tile_y in 0..32u32 {
        for tile_x in 0..32u32 {
            let map_offset = map_base + (tile_y * 32 + tile_x) as usize;
            let index = snapshot.vram.get(map_offset).copied().unwrap_or(0);
            let attribute = if snapshot.cgb {
                snapshot.vram.get(0x2000 + map_offset).copied().unwrap_or(0)
            } else {
                0
            };
            let bank = usize::from((attribute >> 3) & 1);
            let palette_bank = usize::from(attribute & 7);
            let hflip = attribute & 0x20 != 0;
            let vflip = attribute & 0x40 != 0;
            let tile_offset = if lcdc & 0x10 != 0 {
                usize::from(index) * 16
            } else if index >= 0x80 {
                0x8800 + usize::from(index - 0x80) * 16
            } else {
                0x9000 + usize::from(index) * 16
            };
            let tile_offset = tile_offset + bank * 0x2000;
            let pixels = decode_tile_gb(&snapshot.vram[tile_offset.min(snapshot.vram.len())..], 0);
            for y in 0..8u32 {
                for x in 0..8u32 {
                    let source_x = if hflip { 7 - x } else { x };
                    let source_y = if vflip { 7 - y } else { y };
                    let value = usize::from(pixels[(source_y * 8 + source_x) as usize] & 3);
                    let palette_index = if snapshot.cgb {
                        palette_bank * 4 + value
                    } else {
                        value
                    };
                    let color = gb_color(snapshot, palette_index);
                    set_pixel(
                        &mut rgba,
                        width,
                        tile_x * 8 + x,
                        tile_y * 8 + y,
                        color,
                        zoom,
                    );
                }
            }
        }
    }
    Rendered {
        width,
        height,
        rgba,
    }
}

fn snapshot_for(emulator: Option<&Rc<RefCell<Emulator>>>) -> Option<VideoSnapshot> {
    emulator
        .and_then(|emulator| emulator.try_borrow_mut().ok())
        .and_then(|mut emulator| emulator.video_snapshot())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PaletteTab {
    #[default]
    Background,
    Object,
}

/// The `Tools > Palette viewer…` window.
pub struct PaletteViewer {
    /// Whether the window is open.
    pub open: bool,
    tab: PaletteTab,
    snapshot: Option<VideoSnapshot>,
    fetched: Option<Instant>,
}

impl Default for PaletteViewer {
    fn default() -> Self {
        Self {
            open: false,
            tab: PaletteTab::Background,
            snapshot: None,
            fetched: None,
        }
    }
}

impl PaletteViewer {
    /// Draws the window; `emulator` is `None` before a ROM is opened.
    pub fn window(&mut self, ctx: &egui::Context, emulator: Option<&Rc<RefCell<Emulator>>>) {
        if !self.open {
            return;
        }
        let stale = self
            .fetched
            .is_none_or(|fetched| fetched.elapsed() >= REFRESH_INTERVAL);
        if stale && let Some(snapshot) = snapshot_for(emulator) {
            self.snapshot = Some(snapshot);
            self.fetched = Some(Instant::now());
        }
        let mut open = self.open;
        let mut refresh = false;
        egui::Window::new("Palette viewer")
            .open(&mut open)
            .default_size([560.0, 420.0])
            .resizable(true)
            .show(ctx, |ui| {
                let Some(snapshot) = self.snapshot.as_ref() else {
                    ui.label("Open a ROM to inspect its palettes.");
                    return;
                };
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, PaletteTab::Background, "Background");
                    ui.selectable_value(&mut self.tab, PaletteTab::Object, "Object");
                    ui.separator();
                    if ui.button("Refresh").clicked() {
                        refresh = true;
                    }
                    ui.label(format!(
                        "{} · {} entries",
                        snapshot.platform.label(),
                        snapshot.palette.len()
                    ));
                });
                ui.separator();
                if snapshot.platform == PlatformKind::Gb && !snapshot.cgb {
                    ui.label("DMG shades (BGP, OBP0, OBP1):");
                }
                let (start, end) = match (snapshot.platform, self.tab) {
                    (PlatformKind::Gba, PaletteTab::Background) => (0, 256),
                    (PlatformKind::Gba, PaletteTab::Object) => (256, 512),
                    (PlatformKind::Gb, PaletteTab::Background) => (0, 32),
                    (PlatformKind::Gb, PaletteTab::Object) => (32, 64),
                };
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for row_start in (start..end).step_by(16) {
                        ui.horizontal(|ui| {
                            for index in row_start..(row_start + 16).min(end) {
                                let value = snapshot.palette.get(index).copied().unwrap_or(0);
                                let [r, g, b] = rgb555(value);
                                let (rect, response) = ui.allocate_exact_size(
                                    egui::vec2(34.0, 34.0),
                                    egui::Sense::click(),
                                );
                                ui.painter().rect_filled(
                                    rect,
                                    3.0,
                                    egui::Color32::from_rgb(r, g, b),
                                );
                                ui.painter().rect_stroke(
                                    rect,
                                    3.0,
                                    egui::Stroke::new(1.0, egui::Color32::DARK_GRAY),
                                    egui::StrokeKind::Inside,
                                );
                                let label = format!("{index:03}\n{:02X}{:02X}{:02X}", r, g, b);
                                ui.painter().text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    label,
                                    egui::TextStyle::Small.resolve(ui.style()),
                                    egui::Color32::WHITE,
                                );
                                if response.on_hover_text(hex_color(value)).clicked() {
                                    ui.ctx().copy_text(hex_color(value));
                                }
                            }
                        });
                    }
                });
                ui.small("Click a swatch to copy its #RRGGBB value.");
            });
        if refresh {
            self.fetched = None;
        }
        self.open = open;
    }
}

/// The `Tools > Tile viewer…` and `Tools > Map viewer…` windows.
pub struct AssetViewer {
    /// Whether the window is open.
    pub open: bool,
    kind: AssetKind,
    snapshot: Option<VideoSnapshot>,
    fetched: Option<Instant>,
    texture: Option<egui::TextureHandle>,
    bpp: u8,
    bank: usize,
    first: usize,
    count: usize,
    layer: usize,
    zoom: usize,
    message: Option<String>,
}

/// Which asset window a [`AssetViewer`] shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetKind {
    /// Tile sheet.
    Tile,
    /// Background map.
    Map,
}

impl AssetViewer {
    /// A closed tile viewer.
    #[must_use]
    pub fn tiles() -> Self {
        Self {
            open: false,
            kind: AssetKind::Tile,
            snapshot: None,
            fetched: None,
            texture: None,
            bpp: 4,
            bank: 0,
            first: 0,
            count: 256,
            layer: 0,
            zoom: 2,
            message: None,
        }
    }

    /// A closed map viewer.
    #[must_use]
    pub fn map() -> Self {
        Self {
            kind: AssetKind::Map,
            zoom: 1,
            ..Self::tiles()
        }
    }

    fn rendered(&self) -> Option<Rendered> {
        let snapshot = self.snapshot.as_ref()?;
        match (snapshot.platform, self.kind) {
            (PlatformKind::Gb, AssetKind::Tile) => Some(render_tiles(
                snapshot, 2, self.bank, self.first, self.count, self.zoom,
            )),
            (PlatformKind::Gba, AssetKind::Tile) => Some(render_tiles(
                snapshot,
                if self.bpp == 8 { 8 } else { 4 },
                self.bank,
                self.first,
                self.count,
                self.zoom,
            )),
            (PlatformKind::Gb, AssetKind::Map) => Some(render_gb_map(snapshot, self.zoom)),
            (PlatformKind::Gba, AssetKind::Map) => {
                render_gba_map(snapshot, self.layer.min(3), self.zoom).ok()
            }
        }
    }

    /// Draws the window; `emulator` is `None` before a ROM is opened.
    pub fn window(&mut self, ctx: &egui::Context, emulator: Option<&Rc<RefCell<Emulator>>>) {
        if !self.open {
            return;
        }
        let stale = self
            .fetched
            .is_none_or(|fetched| fetched.elapsed() >= REFRESH_INTERVAL);
        if stale && let Some(snapshot) = snapshot_for(emulator) {
            self.snapshot = Some(snapshot);
            self.fetched = Some(Instant::now());
            self.texture = None;
        }
        let mut open = self.open;
        let mut refresh = false;
        let mut save = false;
        let mut rebuild = self.texture.is_none();
        egui::Window::new(match self.kind {
            AssetKind::Tile => "Tile viewer",
            AssetKind::Map => "Map viewer",
        })
        .open(&mut open)
        .default_size([620.0, 520.0])
        .resizable(true)
        .show(ctx, |ui| {
            let Some(snapshot) = self.snapshot.as_ref() else {
                ui.label("Open a ROM to inspect its video memory.");
                return;
            };
            ui.horizontal(|ui| {
                ui.label(snapshot.platform.label());
                ui.separator();
                match snapshot.platform {
                    PlatformKind::Gba if self.kind == AssetKind::Tile => {
                        let before = (self.bpp, self.bank, self.first, self.count, self.zoom);
                        egui::ComboBox::from_label("bpp")
                            .selected_text(if self.bpp == 8 { "8bpp" } else { "4bpp" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.bpp, 4, "4bpp");
                                ui.selectable_value(&mut self.bpp, 8, "8bpp");
                            });
                        egui::ComboBox::from_label("palette bank")
                            .selected_text(format!("{}", self.bank))
                            .show_ui(ui, |ui| {
                                for bank in 0..16 {
                                    ui.selectable_value(&mut self.bank, bank, format!("{bank}"));
                                }
                            });
                        ui.add(
                            egui::DragValue::new(&mut self.first)
                                .range(0..=3000)
                                .prefix("first "),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.count)
                                .range(1..=1024)
                                .prefix("count "),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.zoom)
                                .range(1..=4)
                                .prefix("zoom "),
                        );
                        if (self.bpp, self.bank, self.first, self.count, self.zoom) != before {
                            rebuild = true;
                        }
                    }
                    PlatformKind::Gb if self.kind == AssetKind::Tile => {
                        let before = (self.bank, self.first, self.count, self.zoom);
                        egui::ComboBox::from_label("palette")
                            .selected_text(format!("DMG/CGB {}", self.bank))
                            .show_ui(ui, |ui| {
                                for bank in 0..8 {
                                    ui.selectable_value(&mut self.bank, bank, format!("{bank}"));
                                }
                            });
                        ui.add(
                            egui::DragValue::new(&mut self.first)
                                .range(0..=1000)
                                .prefix("first "),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.count)
                                .range(1..=1024)
                                .prefix("count "),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.zoom)
                                .range(1..=4)
                                .prefix("zoom "),
                        );
                        if (self.bank, self.first, self.count, self.zoom) != before {
                            rebuild = true;
                        }
                    }
                    _ => {
                        let before = (self.layer, self.zoom);
                        if snapshot.platform == PlatformKind::Gba {
                            egui::ComboBox::from_label("layer")
                                .selected_text(format!("BG{}", self.layer))
                                .show_ui(ui, |ui| {
                                    for layer in 0..4 {
                                        ui.selectable_value(
                                            &mut self.layer,
                                            layer,
                                            format!("BG{layer}"),
                                        );
                                    }
                                });
                        }
                        ui.add(
                            egui::DragValue::new(&mut self.zoom)
                                .range(1..=4)
                                .prefix("zoom "),
                        );
                        if (self.layer, self.zoom) != before {
                            rebuild = true;
                        }
                    }
                }
                ui.separator();
                if ui.button("Refresh").clicked() {
                    refresh = true;
                }
                if ui.button("Save PNG…").clicked() {
                    save = true;
                }
            });
            if let Some(message) = self.message.as_deref() {
                ui.colored_label(egui::Color32::LIGHT_RED, message);
            } else if snapshot.platform == PlatformKind::Gba && self.kind == AssetKind::Map {
                let dispcnt = io16(snapshot, 0);
                let scroll = io16(snapshot, 0x10 + self.layer * 4);
                let scroll_y = io16(snapshot, 0x12 + self.layer * 4);
                ui.small(format!(
                    "mode {}, BG{} at scroll {scroll}, {scroll_y}",
                    dispcnt & 7,
                    self.layer
                ));
            } else if snapshot.platform == PlatformKind::Gb && self.kind == AssetKind::Map {
                let scroll = snapshot.io.get(0x43).copied().unwrap_or(0);
                let scroll_y = snapshot.io.get(0x42).copied().unwrap_or(0);
                ui.small(format!(
                    "LCDC {:02X}, scroll {scroll}, {scroll_y}",
                    snapshot.io.get(0x40).copied().unwrap_or(0)
                ));
            }
            if self.snapshot.is_some() {
                let rendered = self.rendered();
                if rebuild {
                    self.texture = rendered
                        .as_ref()
                        .map(|rendered| rendered.color_image())
                        .map(|image| {
                            ctx.load_texture("asset-view", image, egui::TextureOptions::NEAREST)
                        });
                }
                if let Some(texture) = self.texture.as_ref() {
                    let size = texture.size_vec2();
                    let available = ui.available_size();
                    let scale = (available.x / size.x).min(available.y / size.y).min(1.0);
                    let size = size * scale.max(0.05);
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().image(
                        texture.id(),
                        rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                    if save {
                        self.message = None;
                    }
                    if save
                        && let Some(rendered) = rendered
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("PNG image", &["png"])
                            .set_file_name(match self.kind {
                                AssetKind::Tile => "tiles.png",
                                AssetKind::Map => "map.png",
                            })
                            .save_file()
                        && let Err(message) = rendered.save_png(&path)
                    {
                        self.message = Some(message);
                    }
                } else if self.kind == AssetKind::Map {
                    ui.label("This layer cannot be decoded.");
                }
            }
        });
        if refresh {
            self.fetched = None;
            self.texture = None;
        }
        self.open = open;
    }
}

/// Smoke check: palette decoding, tile decoding and PNG export through `util-image`.
pub fn smoke() -> Result<(), String> {
    let black = rgb555(0);
    let white = rgb555(0x7FFF);
    let red = rgb555(0x001F);
    if black != [0, 0, 0] || white != [0xFF, 0xFF, 0xFF] || red != [0xFF, 0, 0] {
        return Err("RGB555 decoding is wrong".to_owned());
    }
    if hex_color(0x03E0) != "#00FF00" {
        return Err("hex palette formatting is wrong".to_owned());
    }

    let mut tile = vec![0u8; 64];
    tile[0] = 0x1F;
    let pixels = decode_tile(&tile, 0, 4);
    if pixels[0] != 0xF || pixels[1] != 1 {
        return Err("4bpp tile decoding is wrong".to_owned());
    }
    let snapshot = VideoSnapshot {
        platform: PlatformKind::Gba,
        vram: vec![0; 0x18000],
        palette: vec![0x7FFF, 0x001F, 0x03E0, 0x7C00],
        io: vec![0; 0x400],
        oam: vec![0; 0x400],
        cgb: false,
    };
    let rendered = render_tiles(&snapshot, 4, 0, 0, 16, 1);
    if rendered.width != 128 || rendered.height != 8 || rendered.rgba.len() != 128 * 8 * 4 {
        return Err("tile sheet has the wrong dimensions".to_owned());
    }
    let path = std::env::temp_dir().join(format!("mgba-ui-tiles-{}.png", std::process::id()));
    rendered.save_png(&path)?;
    let decoded =
        Image::load(&path).ok_or_else(|| "cannot decode the exported tile PNG".to_owned())?;
    let _ = std::fs::remove_file(&path);
    if decoded.width() != rendered.width || decoded.height() != rendered.height {
        return Err("the tile PNG has the wrong dimensions".to_owned());
    }
    if decoded.get_pixel(0, 0) & 0x00FF_FFFF != 0x00FF_FFFF {
        return Err("the tile PNG lost the palette color".to_owned());
    }

    let map = render_gb_map(
        &VideoSnapshot {
            platform: PlatformKind::Gb,
            vram: vec![0; 0x2000],
            palette: vec![0x7FFF, 0x56B5, 0x294A, 0x0000],
            io: vec![0; 0x80],
            oam: vec![0; 0xA0],
            cgb: false,
        },
        1,
    );
    if map.width != 256 || map.height != 256 {
        return Err("the Game Boy map has the wrong dimensions".to_owned());
    }
    println!(
        "video: palette decode, {} tile(s) rendered, PNG export, map {}x{}",
        rendered.width / 8,
        map.width,
        map.height
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_tiles_and_palette_entries() {
        assert_eq!(rgb555(0x7FFF), [0xFF, 0xFF, 0xFF]);
        assert_eq!(rgb555(0x001F), [0xFF, 0, 0]);
        assert_eq!(rgb555(0x03E0), [0, 0xFF, 0]);
        assert_eq!(hex_color(0x7C00), "#0000FF");

        let mut tile = [0u8; 32];
        tile[0] = 0x21;
        let pixels = decode_tile(&tile, 0, 4);
        assert_eq!(&pixels[..2], &[1, 2]);

        let mut gb = [0u8; 16];
        gb[0] = 0b1000_0001;
        gb[1] = 0b0000_0010;
        let pixels = decode_tile_gb(&gb, 0);
        assert_eq!(pixels[0], 1);
        assert_eq!(pixels[7], 1);
        assert_eq!(pixels[6], 2);
    }
}

#[cfg(test)]
mod ui_tests {
    use super::*;
    use crate::cheats::Cheats;
    use crate::log_view::LogViewer;
    use crate::memory_view::MemoryViewer;
    use crate::overrides_dialog::OverridesDialog;
    use crate::save_view::SaveTools;
    use crate::settings::Settings;
    use crate::settings_dialog::SettingsDialog;

    fn gba_emulator() -> Rc<RefCell<Emulator>> {
        let mut rom = vec![0u8; 0x8000];
        rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
        rom[0xAC..0xB0].copy_from_slice(b"AGFE");
        rom[0xB2] = 0x96;
        Rc::new(RefCell::new(
            Emulator::from_rom_with_model(rom, None, None).expect("synthetic GBA"),
        ))
    }

    fn gb_emulator() -> Rc<RefCell<Emulator>> {
        let mut rom = vec![0u8; 0x8000];
        rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
        rom[0x134..0x13C].copy_from_slice(b"SMOKEGB\0");
        Rc::new(RefCell::new(
            Emulator::from_rom_with_model(rom, None, None).expect("synthetic GB"),
        ))
    }

    #[test]
    fn gb_dialogs_render_headlessly() {
        let emulator = gb_emulator();
        emulator.borrow_mut().run_frame();
        let ctx = egui::Context::default();
        let mut palette = PaletteViewer {
            open: true,
            ..PaletteViewer::default()
        };
        let mut tiles = AssetViewer::tiles();
        tiles.open = true;
        let mut map = AssetViewer::map();
        map.open = true;
        let mut memory = MemoryViewer::default();
        memory.open_io();
        let mut overrides = OverridesDialog::default();
        let mut settings = Settings::default();
        overrides.open(Some(&emulator), &settings);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let ctx = ui.ctx().clone();
            palette.window(&ctx, Some(&emulator));
            tiles.window(&ctx, Some(&emulator));
            map.window(&ctx, Some(&emulator));
            memory.window(&ctx, Some(&emulator));
            let _ = overrides.window(&ctx, &mut settings, Some(&emulator));
        });
        output.textures_delta.clear();
    }

    #[test]
    fn dialogs_render_headlessly() {
        let emulator = gba_emulator();
        emulator.borrow_mut().run_frame();
        let ctx = egui::Context::default();
        let mut palette = PaletteViewer {
            open: true,
            ..PaletteViewer::default()
        };
        let mut tiles = AssetViewer::tiles();
        tiles.open = true;
        let mut map = AssetViewer::map();
        map.open = true;
        let mut memory = MemoryViewer::default();
        memory.open_memory();
        let mut log = LogViewer::default();
        log.open = true;
        let mut settings = Settings::default();
        let mut settings_dialog = SettingsDialog::new();
        settings_dialog.open(&settings);
        let mut overrides = OverridesDialog::default();
        overrides.open(Some(&emulator), &settings);
        let mut save = SaveTools::default();
        save.open = true;
        let mut cheats = Some(Cheats::new(PlatformKind::Gba));
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let ctx = ui.ctx().clone();
            palette.window(&ctx, Some(&emulator));
            tiles.window(&ctx, Some(&emulator));
            map.window(&ctx, Some(&emulator));
            memory.window(&ctx, Some(&emulator));
            log.window(&ctx);
            let _ = settings_dialog.window(&ctx);
            let _ = overrides.window(&ctx, &mut settings, Some(&emulator));
            save.window(&ctx, Some(&emulator), &mut cheats);
        });
        output.textures_delta.clear();
    }
}
