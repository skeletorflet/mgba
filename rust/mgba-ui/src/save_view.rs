//! The save converter and GameShark code editor.
//!
//! Detection and conversion use the ported save-data constants: Game Boy Advance capacity and
//! EEPROM byte order come from `gba-savedata`, MBC2 packing from `gb-mbc`, and SharkPort/GSV
//! containers from `gba-sharkport`. Raw import/export goes through the running core's save
//! medium, so it works for both platforms.

use std::cell::RefCell;
use std::rc::Rc;

use eframe::egui;
use gba_savedata::{
    GBA_SIZE_EEPROM, GBA_SIZE_EEPROM512, GBA_SIZE_FLASH1M, GBA_SIZE_FLASH512, GBA_SIZE_SRAM,
    GBA_SIZE_SRAM512, SavedataType,
};

use crate::cheats::Cheats;
use crate::emulator::Emulator;

/// Byte order of EEPROM and packed MBC2 save images.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endian {
    /// No swapping.
    None,
    /// Little endian.
    Little,
    /// Big endian.
    Big,
}

impl Endian {
    const fn label(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Little => "little endian",
            Self::Big => "big endian",
        }
    }

    const fn flipped(self) -> Option<Self> {
        match self {
            Self::Little => Some(Self::Big),
            Self::Big => Some(Self::Little),
            Self::None => None,
        }
    }
}

/// The cartridge family a save belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveKind {
    /// Game Boy Advance with its save type.
    Gba(SavedataType),
    /// Game Boy with its MBC id (`GB_MBC_AUTODETECT` for raw SRAM).
    Gb(i32),
}

/// One detected input format.
#[derive(Clone, Debug)]
pub struct SaveFormat {
    /// Label shown in the combo boxes.
    pub label: String,
    /// Save bytes exactly as they appear in the file.
    pub data: Vec<u8>,
    /// Cartridge family and save type.
    pub kind: SaveKind,
    /// Byte order of the payload.
    pub endian: Endian,
    /// Whether the bytes came out of a container (SharkPort/GSV).
    pub container: bool,
}

impl SaveFormat {
    fn raw(&self) -> Self {
        Self {
            label: self.label.clone(),
            data: self.data.clone(),
            kind: self.kind,
            endian: self.endian,
            container: false,
        }
    }
}

/// Detects the save formats a file may contain.
#[must_use]
pub fn detect(data: &[u8]) -> Vec<SaveFormat> {
    let mut formats = Vec::new();
    if let Some(payload) = gba_sharkport::sharkport_get_payload(data, false) {
        formats.push(SaveFormat {
            label: format!("SharkPort ({} bytes)", payload.payload.len()),
            data: payload.payload,
            kind: SaveKind::Gba(SavedataType::AutoDetect),
            endian: Endian::None,
            container: true,
        });
        return formats;
    }
    if data.starts_with(b"ADVSAVEG")
        && let Some(payload) = gba_sharkport::gsv_get_payload(data, false)
    {
        formats.push(SaveFormat {
            label: format!("GameShark Advance SP ({} bytes)", payload.payload.len()),
            data: payload.payload,
            kind: SaveKind::Gba(SavedataType::AutoDetect),
            endian: Endian::None,
            container: true,
        });
        return formats;
    }

    let size = data.len();
    let (base, rtc) = if size & 0xFF == 0x10 {
        (size & !0xFF, true)
    } else {
        (size, false)
    };
    let suffix = if rtc { " + RTC" } else { "" };
    let mut push = |label: String, kind: SaveKind, endian: Endian| {
        formats.push(SaveFormat {
            label: format!("{label} ({base} bytes{suffix})"),
            data: if rtc {
                data[..base].to_vec()
            } else {
                data.to_vec()
            },
            kind,
            endian,
            container: false,
        });
    };
    const GB_SIZES: &[usize] = &[0x800, 0x2000, 0x8000, 0x10000, 0x20000];
    if base == 0x100 {
        push(
            "Game Boy packed MBC2".to_owned(),
            SaveKind::Gb(2),
            Endian::Little,
        );
        push(
            "Game Boy packed MBC2".to_owned(),
            SaveKind::Gb(2),
            Endian::Big,
        );
    }
    if base == 0x200 {
        push(
            "Game Boy unpacked MBC2".to_owned(),
            SaveKind::Gb(2),
            Endian::None,
        );
    }
    if GB_SIZES.contains(&base) {
        push("Game Boy SRAM".to_owned(), SaveKind::Gb(-1), Endian::None);
    }
    for (size, save_type) in [
        (GBA_SIZE_EEPROM512, SavedataType::Eeprom512),
        (GBA_SIZE_EEPROM, SavedataType::Eeprom),
        (GBA_SIZE_SRAM, SavedataType::Sram),
        (GBA_SIZE_SRAM512, SavedataType::Sram512),
        (GBA_SIZE_FLASH512, SavedataType::Flash512),
        (GBA_SIZE_FLASH1M, SavedataType::Flash1m),
    ] {
        if base == size {
            match save_type {
                SavedataType::Eeprom512 | SavedataType::Eeprom => {
                    push(
                        "GBA EEPROM".to_owned(),
                        SaveKind::Gba(save_type),
                        Endian::Little,
                    );
                    push(
                        "GBA EEPROM".to_owned(),
                        SaveKind::Gba(save_type),
                        Endian::Big,
                    );
                }
                SavedataType::Sram => push(
                    "GBA SRAM".to_owned(),
                    SaveKind::Gba(save_type),
                    Endian::None,
                ),
                SavedataType::Sram512 => push(
                    "GBA SRAM512".to_owned(),
                    SaveKind::Gba(save_type),
                    Endian::None,
                ),
                SavedataType::Flash512 => push(
                    "GBA Flash 512 KiB".to_owned(),
                    SaveKind::Gba(save_type),
                    Endian::None,
                ),
                SavedataType::Flash1m => push(
                    "GBA Flash 1 MiB".to_owned(),
                    SaveKind::Gba(save_type),
                    Endian::None,
                ),
                _ => {}
            }
        }
    }
    formats
}

fn swap_eeprom(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    for chunk in out.as_chunks_mut::<8>().0 {
        chunk.reverse();
    }
    out
}

fn is_mbc2(mbc: i32) -> bool {
    gb_mbc::MbcType::from_raw(mbc) == Some(gb_mbc::MbcType::Mbc2)
}

fn mbc2_unpack(data: &[u8], endian: Endian) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 2);
    for &byte in data {
        match endian {
            Endian::Big => {
                out.push(0xF0 | (byte >> 4));
                out.push(0xF0 | (byte & 0x0F));
            }
            _ => {
                out.push(0xF0 | (byte & 0x0F));
                out.push(0xF0 | (byte >> 4));
            }
        }
    }
    out
}

fn mbc2_pack(data: &[u8], endian: Endian) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 2);
    for pair in data.as_chunks::<2>().0 {
        let byte = match endian {
            Endian::Big => ((pair[0] & 0x0F) << 4) | (pair[1] & 0x0F),
            _ => (pair[0] & 0x0F) | ((pair[1] & 0x0F) << 4),
        };
        out.push(byte);
    }
    out
}

/// Converts one detected save to another format.
pub fn convert(input: &SaveFormat, target: &SaveFormat) -> Result<Vec<u8>, String> {
    if std::mem::discriminant(&input.kind) != std::mem::discriminant(&target.kind) {
        return Err("save games cannot be converted between platforms".to_owned());
    }
    let mut bytes = input.data.clone();
    match input.kind {
        SaveKind::Gba(save_type) => {
            if save_type.is_eeprom() && input.endian != target.endian {
                bytes = swap_eeprom(&bytes);
            }
            if let Some(capacity) = match target.kind {
                SaveKind::Gba(target_type) => target_type.capacity(),
                SaveKind::Gb(_) => None,
            } {
                bytes.resize(capacity, 0xFF);
            }
        }
        SaveKind::Gb(mbc) if is_mbc2(mbc) => {
            if input.data.len() == 0x100 && target.data.len() == 0x200 {
                bytes = mbc2_unpack(&input.data, input.endian);
            } else if input.data.len() == 0x200 && target.data.len() == 0x100 {
                bytes = mbc2_pack(&input.data, target.endian);
            } else if input.data.len() == 0x100 && target.data.len() == 0x100 {
                bytes = input.data.iter().map(|byte| byte.rotate_left(4)).collect();
            }
        }
        SaveKind::Gb(_) => {}
    }
    let capacity = match target.kind {
        SaveKind::Gba(save_type) => save_type.capacity().unwrap_or(target.data.len()),
        SaveKind::Gb(_) => target.data.len(),
    };
    bytes.resize(capacity, 0xFF);
    bytes.truncate(capacity);
    Ok(bytes)
}

fn possible_formats(input: &SaveFormat) -> Vec<SaveFormat> {
    let mut formats = Vec::new();
    if input.container {
        formats.push(input.raw());
    }
    if let Some(endian) = input.endian.flipped() {
        formats.push(SaveFormat {
            label: format!("{} ({})", input.label, endian.label()),
            data: input.data.clone(),
            kind: input.kind,
            endian,
            container: false,
        });
    }
    if input.data.len() & 0xFF == 0x10 {
        formats.push(SaveFormat {
            label: format!("{} without RTC", input.label),
            data: input.data[..input.data.len() & !0xFF].to_vec(),
            kind: input.kind,
            endian: input.endian,
            container: false,
        });
    }
    match input.kind {
        SaveKind::Gb(mbc) if is_mbc2(mbc) && input.data.len() == 0x100 => {
            formats.push(SaveFormat {
                label: format!("{} unpacked MBC2", input.label),
                data: input.data.clone(),
                kind: input.kind,
                endian: Endian::None,
                container: false,
            });
        }
        SaveKind::Gb(mbc) if is_mbc2(mbc) && input.data.len() == 0x200 => {
            for endian in [Endian::Little, Endian::Big] {
                formats.push(SaveFormat {
                    label: format!("{} packed MBC2 ({})", input.label, endian.label()),
                    data: input.data.clone(),
                    kind: input.kind,
                    endian,
                    container: false,
                });
            }
        }
        SaveKind::Gba(save_type) => {
            for target in [
                SavedataType::Sram,
                SavedataType::Sram512,
                SavedataType::Flash512,
                SavedataType::Flash1m,
                SavedataType::Eeprom,
                SavedataType::Eeprom512,
            ] {
                if target == save_type {
                    continue;
                }
                let Some(capacity) = target.capacity() else {
                    continue;
                };
                if capacity < input.data.len() {
                    continue;
                }
                formats.push(SaveFormat {
                    label: format!("{} as {target:?} ({capacity} bytes)", input.label),
                    data: input.data.clone(),
                    kind: SaveKind::Gba(target),
                    endian: if target.is_eeprom() {
                        input.endian
                    } else {
                        Endian::None
                    },
                    container: false,
                });
            }
        }
        _ => {}
    }
    formats
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SaveTab {
    #[default]
    Converter,
    GameShark,
}

/// The `Tools > Save converter…` window.
pub struct SaveTools {
    /// Whether the window is open.
    pub open: bool,
    tab: SaveTab,
    input_path: String,
    output_path: String,
    formats: Vec<SaveFormat>,
    inputs: Vec<SaveFormat>,
    outputs: Vec<SaveFormat>,
    input_index: usize,
    output_index: usize,
    message: Option<String>,
    code_input: String,
    cheat_message: Option<String>,
    remove: Option<usize>,
    toggle: Option<(usize, bool)>,
}

impl Default for SaveTools {
    fn default() -> Self {
        Self {
            open: false,
            tab: SaveTab::Converter,
            input_path: String::new(),
            output_path: String::new(),
            formats: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            input_index: 0,
            output_index: 0,
            message: None,
            code_input: String::new(),
            cheat_message: None,
            remove: None,
            toggle: None,
        }
    }
}

impl SaveTools {
    fn load(&mut self) {
        self.formats.clear();
        self.inputs.clear();
        self.outputs.clear();
        self.message = None;
        if self.input_path.trim().is_empty() {
            self.message = Some("Choose an input save file".to_owned());
            return;
        }
        match std::fs::read(self.input_path.trim()) {
            Ok(data) => {
                self.formats = detect(&data);
                self.inputs = self.formats.clone();
                if self.formats.is_empty() {
                    self.message = Some(format!("{} is not a recognised save", self.input_path));
                } else {
                    self.input_index = 0;
                    self.refresh_outputs();
                }
            }
            Err(error) => self.message = Some(format!("cannot read {}: {error}", self.input_path)),
        }
    }

    fn refresh_outputs(&mut self) {
        self.outputs.clear();
        self.output_index = 0;
        if let Some(input) = self.inputs.get(self.input_index) {
            self.outputs = possible_formats(input);
            if self.outputs.is_empty() {
                self.outputs.push(input.raw());
            }
        }
    }

    fn convert(&mut self) {
        let Some(input) = self.inputs.get(self.input_index) else {
            return;
        };
        let Some(output) = self.outputs.get(self.output_index) else {
            return;
        };
        let result = convert(input, output);
        match result {
            Ok(bytes) => {
                let path = if self.output_path.trim().is_empty() {
                    format!("{}.converted.sav", self.input_path)
                } else {
                    self.output_path.clone()
                };
                match std::fs::write(&path, &bytes) {
                    Ok(()) => {
                        self.message = Some(format!("wrote {} bytes to {path}", bytes.len()));
                    }
                    Err(error) => self.message = Some(format!("cannot write {path}: {error}")),
                }
            }
            Err(message) => self.message = Some(message),
        }
    }

    fn export_raw(&mut self, emulator: Option<&Rc<RefCell<Emulator>>>) {
        let Some(emulator) = emulator else {
            self.message = Some("Open a ROM first".to_owned());
            return;
        };
        let bytes = emulator.borrow_mut().save_media();
        let Some(bytes) = bytes else {
            self.message = Some("The cartridge exposes no save medium".to_owned());
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Save game", &["sav", "bin"])
            .set_file_name("save.sav")
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, &bytes) {
            Ok(()) => self.message = Some(format!("exported {} bytes", bytes.len())),
            Err(error) => self.message = Some(format!("cannot write {}: {error}", path.display())),
        }
    }

    fn import_raw(&mut self, emulator: Option<&Rc<RefCell<Emulator>>>) {
        let Some(emulator) = emulator else {
            self.message = Some("Open a ROM first".to_owned());
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Save game", &["sav", "bin"])
            .pick_file()
        else {
            return;
        };
        match std::fs::read(&path) {
            Ok(bytes) => {
                if emulator.borrow_mut().load_save_media(&bytes) {
                    self.message = Some(format!("imported {} bytes", bytes.len()));
                } else {
                    self.message = Some("the core rejected the save medium".to_owned());
                }
            }
            Err(error) => self.message = Some(format!("cannot read {}: {error}", path.display())),
        }
    }

    fn converter_ui(&mut self, ui: &mut egui::Ui, emulator: Option<&Rc<RefCell<Emulator>>>) {
        ui.horizontal(|ui| {
            ui.label("Input");
            ui.add(egui::TextEdit::singleline(&mut self.input_path).desired_width(320.0));
            if ui.button("Browse…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter(
                        "Save games and states",
                        &["sav", "gsv", "xps", "bin", "sgm"],
                    )
                    .add_filter("All files", &["*"])
                    .pick_file()
            {
                self.input_path = path.to_string_lossy().into_owned();
                self.load();
            }
            if ui.button("Detect").clicked() {
                self.load();
            }
        });
        if !self.inputs.is_empty() {
            ui.horizontal(|ui| {
                ui.label("Input format");
                let selected = self
                    .inputs
                    .get(self.input_index)
                    .map_or_else(|| "—".to_owned(), |format| format.label.clone());
                let mut changed = false;
                egui::ComboBox::from_id_salt("save_input_format")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for (index, format) in self.inputs.iter().enumerate() {
                            if ui
                                .selectable_label(self.input_index == index, &format.label)
                                .clicked()
                            {
                                self.input_index = index;
                                changed = true;
                            }
                        }
                    });
                if changed {
                    self.refresh_outputs();
                }
            });
            ui.horizontal(|ui| {
                ui.label("Output format");
                let selected = self
                    .outputs
                    .get(self.output_index)
                    .map_or_else(|| "—".to_owned(), |format| format.label.clone());
                egui::ComboBox::from_id_salt("save_output_format")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for (index, format) in self.outputs.iter().enumerate() {
                            ui.selectable_value(&mut self.output_index, index, &format.label);
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Output");
                ui.add(egui::TextEdit::singleline(&mut self.output_path).desired_width(320.0));
                if ui.button("Browse…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Save game", &["sav", "bin"])
                        .set_file_name("converted.sav")
                        .save_file()
                {
                    self.output_path = path.to_string_lossy().into_owned();
                }
                if ui.button("Convert").clicked() {
                    self.convert();
                }
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Export raw save…").clicked() {
                self.export_raw(emulator);
            }
            if ui.button("Import raw save…").clicked() {
                self.import_raw(emulator);
            }
        });
        if let Some(message) = self.message.as_deref() {
            ui.small(message);
        }
    }

    fn gameshark_ui(
        &mut self,
        ui: &mut egui::Ui,
        emulator: Option<&Rc<RefCell<Emulator>>>,
        cheats: &mut Option<Cheats>,
    ) {
        ui.label("GameShark / Game Genie / Code Breaker");
        ui.horizontal(|ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.code_input)
                    .desired_width(260.0)
                    .hint_text("XXXXXXXX XXXXXXXX"),
            );
            let add = ui.button("Add code").clicked()
                || (response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if add {
                let code = self.code_input.trim().to_owned();
                match (emulator, cheats.as_mut()) {
                    (Some(emulator), Some(cheats)) => {
                        match cheats.add(&mut emulator.borrow_mut(), &code) {
                            Ok(()) => {
                                self.cheat_message = Some(format!("added {code}"));
                                self.code_input.clear();
                            }
                            Err(message) => self.cheat_message = Some(message),
                        }
                    }
                    _ => self.cheat_message = Some("Open a ROM first".to_owned()),
                }
            }
        });
        if let Some(message) = self.cheat_message.as_deref() {
            ui.small(message);
        }
        ui.separator();
        let Some(cheats) = cheats.as_ref() else {
            ui.label("Open a ROM to edit GameShark codes.");
            return;
        };
        if cheats.is_empty() {
            ui.label("No codes yet.");
        }
        for (index, entry) in cheats.entries().iter().enumerate() {
            ui.horizontal(|ui| {
                let mut enabled = entry.enabled;
                if ui.checkbox(&mut enabled, "").changed() {
                    self.toggle = Some((index, enabled));
                }
                ui.monospace(&entry.code);
                if ui.small_button("Remove").clicked() {
                    self.remove = Some(index);
                }
            });
        }
    }

    /// Draws the window.
    pub fn window(
        &mut self,
        ctx: &egui::Context,
        emulator: Option<&Rc<RefCell<Emulator>>>,
        cheats: &mut Option<Cheats>,
    ) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new("Save converter")
            .open(&mut open)
            .default_size([700.0, 500.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, SaveTab::Converter, "Converter");
                    ui.selectable_value(&mut self.tab, SaveTab::GameShark, "GameShark");
                });
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                    SaveTab::Converter => self.converter_ui(ui, emulator),
                    SaveTab::GameShark => self.gameshark_ui(ui, emulator, cheats),
                });
            });
        self.open = open;
        if let Some((index, enabled)) = self.toggle.take()
            && let Some(cheats) = cheats.as_mut()
        {
            cheats.set_enabled(index, enabled);
        }
        if let Some(index) = self.remove.take()
            && let (Some(cheats), Some(emulator)) = (cheats.as_mut(), emulator)
        {
            match cheats.remove(&mut emulator.borrow_mut(), index) {
                Ok(()) => self.cheat_message = Some("removed".to_owned()),
                Err(message) => self.cheat_message = Some(message),
            }
        }
    }
}

/// Smoke check: save detection, EEPROM swapping, MBC2 packing and a raw round trip.
pub fn smoke() -> Result<(), String> {
    let sram = vec![0xAA; GBA_SIZE_SRAM];
    let formats = detect(&sram);
    if !formats
        .iter()
        .any(|format| matches!(format.kind, SaveKind::Gba(SavedataType::Sram)))
    {
        return Err("GBA SRAM was not detected by size".to_owned());
    }
    let eeprom = SaveFormat {
        label: "eeprom".to_owned(),
        data: (0..GBA_SIZE_EEPROM).map(|value| value as u8).collect(),
        kind: SaveKind::Gba(SavedataType::Eeprom),
        endian: Endian::Little,
        container: false,
    };
    let flipped = SaveFormat {
        endian: Endian::Big,
        ..eeprom.clone()
    };
    let converted = convert(&eeprom, &flipped)?;
    if converted[..8] != eeprom.data[..8].iter().rev().copied().collect::<Vec<_>>()[..] {
        return Err("EEPROM byte swapping is wrong".to_owned());
    }
    let packed = vec![0x12; 0x100];
    let unpacked = mbc2_unpack(&packed, Endian::Little);
    if unpacked.len() != 0x200 || unpacked[0] != 0xF2 || unpacked[1] != 0xF1 {
        return Err("MBC2 unpacking is wrong".to_owned());
    }
    let repacked = mbc2_pack(&unpacked, Endian::Little);
    if repacked != packed {
        return Err("MBC2 packing is not the inverse of unpacking".to_owned());
    }
    let target = SaveFormat {
        label: "flash1m".to_owned(),
        data: Vec::new(),
        kind: SaveKind::Gba(SavedataType::Flash1m),
        endian: Endian::None,
        container: false,
    };
    let sram = formats
        .iter()
        .find(|format| matches!(format.kind, SaveKind::Gba(SavedataType::Sram)))
        .ok_or_else(|| "no GBA SRAM format".to_owned())?;
    let converted = convert(sram, &target)?;
    if converted.len() != GBA_SIZE_FLASH1M {
        return Err("save type resizing is wrong".to_owned());
    }
    println!(
        "save converter: {} format(s), {} byte Flash1M target",
        formats.len(),
        converted.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mbc2_and_eeprom_conversions_are_inverse() {
        let packed = [0x12, 0xAB, 0xF0];
        let unpacked = mbc2_unpack(&packed, Endian::Little);
        assert_eq!(&unpacked[..4], &[0xF2, 0xF1, 0xFB, 0xFA]);
        assert_eq!(mbc2_pack(&unpacked, Endian::Little), packed);

        let eeprom = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        assert_eq!(swap_eeprom(&swap_eeprom(&eeprom)), eeprom);
        assert_eq!(&swap_eeprom(&eeprom)[..8], &[8, 7, 6, 5, 4, 3, 2, 1]);
    }
}
