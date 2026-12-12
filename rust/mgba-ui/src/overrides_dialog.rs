//! Per-cartridge override editor (`Tools > Overrides…`).
//!
//! The dialog edits the same keys the ported override databases use: the four-character game
//! code for Game Boy Advance cartridges and the CRC32 of the 0x50-byte header for Game Boy
//! cartridges. Saving stores the values in [`Settings`] and the application reloads the running
//! cartridge so `GbaCore::set_override`/`GbCore::set_override` applies them at reset.

use std::cell::RefCell;
use std::rc::Rc;

use eframe::egui;
use gb_overrides::{GB_MBC_AUTODETECT, Model as GbModel, Override as GbOverride};
use gba_overrides::{
    HW_EREADER, HW_GB_PLAYER, HW_GYRO, HW_LIGHT_SENSOR, HW_RTC, HW_RUMBLE, HW_TILT,
    Override as GbaOverride, SaveType,
};

use crate::emulator::Emulator;
use crate::settings::{RomOverride, Settings};

/// The override key for a cartridge image, without opening a core.
///
/// Game Boy Advance uses the cartridge game code at `0xAC`; Game Boy uses the CRC32 of the
/// 0x50-byte header at `0x100`, the same values the override databases hash.
#[must_use]
pub fn rom_key(rom: &[u8]) -> Option<String> {
    if crate::gba::is_gba_rom(rom) {
        let code = rom.get(0xAC..0xB0)?;
        Some(format!(
            "gba:{}",
            code.iter()
                .map(|&byte| char::from(byte))
                .collect::<String>()
        ))
    } else {
        let header = rom.get(0x100..0x150)?;
        Some(format!("gb:{:08X}", gb_machine::crc32(header)))
    }
}

fn gba_id(key: &str) -> Option<[u8; 4]> {
    let code = key.strip_prefix("gba:")?;
    let mut id = [0u8; 4];
    for (slot, byte) in id.iter_mut().zip(code.bytes()) {
        *slot = byte;
    }
    Some(id)
}

fn gb_crc(key: &str) -> Option<u32> {
    u32::from_str_radix(key.strip_prefix("gb:")?, 16).ok()
}

/// Builds the GBA override for `key`, layering the user's fields over the shipped database.
#[must_use]
pub fn gba_override_for(key: &str, entry: Option<&RomOverride>) -> Option<GbaOverride> {
    let id = gba_id(key)?;
    let mut override_ = GbaOverride::new(id);
    gba_overrides::find(None, &mut override_);
    if let Some(entry) = entry {
        if let Some(save_type) = entry.save_type.as_deref()
            && let Some(parsed) = SaveType::parse(save_type)
        {
            override_.save_type = parsed;
        }
        if let Some(hardware) = entry.hardware {
            override_.hardware = hardware as i32 & !gba_overrides::HW_NO_OVERRIDE;
        }
        if let Some(idle_loop) = entry.idle_loop {
            override_.idle_loop = idle_loop;
        }
        if entry.vba_bug {
            override_.vba_bug_compat = true;
        }
    }
    Some(override_)
}

/// Builds the Game Boy override for `key`, layering the user's fields over the shipped database.
#[must_use]
pub fn gb_override_for(key: &str, entry: Option<&RomOverride>) -> Option<GbOverride> {
    let crc = gb_crc(key)?;
    let mut override_ = GbOverride::new(crc);
    gb_overrides::find(None, &mut override_);
    if let Some(entry) = entry {
        if let Some(model) = entry.model.as_deref()
            && let Some(parsed) = GbModel::parse(model)
        {
            override_.model = parsed;
        }
        if let Some(mbc) = entry.mbc {
            override_.mbc = mbc;
        }
    }
    Some(override_)
}

/// Applies the persisted override and resets the machine.
///
/// Returns whether an override was applied. The core is reset only when a key is available.
pub fn apply(emulator: &mut Emulator, settings: &Settings) -> bool {
    let Some(key) = emulator.override_key() else {
        return false;
    };
    // The global idle-loop/VBA toggles layer under the per-cartridge entry, the way mGBA's
    // command-line overrides sit above the shipped database but below a saved override.
    let mut merged = settings.rom_override(&key).cloned().unwrap_or_default();
    if merged.idle_loop.is_none() && settings.idle_loop != 0 {
        merged.idle_loop = Some(settings.idle_loop);
    }
    merged.vba_bug |= settings.vba_bug;
    if key.starts_with("gba:") {
        gba_override_for(&key, Some(&merged))
            .is_some_and(|override_| emulator.apply_gba_override(override_))
    } else {
        gb_override_for(&key, Some(&merged))
            .is_some_and(|override_| emulator.apply_gb_override(override_))
    }
}

fn hardware_bits(entry: &RomOverride) -> u32 {
    entry.hardware.unwrap_or(0)
}

/// The `Tools > Overrides…` window.
#[derive(Default)]
pub struct OverridesDialog {
    /// Whether the window is open.
    pub open: bool,
    key: Option<String>,
    draft: RomOverride,
    idle_input: String,
    status: Option<String>,
    applied: bool,
}

impl OverridesDialog {
    /// Opens the dialog for the loaded cartridge.
    pub fn open(&mut self, emulator: Option<&Rc<RefCell<Emulator>>>, settings: &Settings) {
        self.key = emulator
            .and_then(|emulator| emulator.try_borrow_mut().ok())
            .and_then(|mut emulator| emulator.override_key());
        self.draft = self
            .key
            .as_deref()
            .and_then(|key| settings.rom_override(key))
            .cloned()
            .unwrap_or_default();
        self.idle_input = self
            .draft
            .idle_loop
            .map_or_else(String::new, |value| format!("{value:08X}"));
        self.status = None;
        self.applied = false;
        self.open = true;
    }

    fn gba_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Save type");
            let current = self.draft.save_type.as_deref().unwrap_or("Auto");
            egui::ComboBox::from_id_salt("override_savetype")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.draft.save_type, None, "Auto");
                    for save_type in [
                        "NONE",
                        "SRAM",
                        "SRAM512",
                        "FLASH512",
                        "FLASH1M",
                        "EEPROM",
                        "EEPROM512",
                    ] {
                        ui.selectable_value(
                            &mut self.draft.save_type,
                            Some(save_type.to_owned()),
                            save_type,
                        );
                    }
                });
        });
        ui.separator();
        ui.label("Hardware");
        let mut bits = hardware_bits(&self.draft);
        let mut changed = false;
        for (bit, label) in [
            (HW_RTC as u32, "Real-time clock"),
            (HW_RUMBLE as u32, "Rumble"),
            (HW_LIGHT_SENSOR as u32, "Solar (light sensor)"),
            (HW_GYRO as u32, "Gyroscope"),
            (HW_TILT as u32, "Tilt sensor"),
            (HW_GB_PLAYER as u32, "Game Boy Player"),
            (HW_EREADER as u32, "e-Reader"),
        ] {
            let mut enabled = bits & bit != 0;
            if ui.checkbox(&mut enabled, label).changed() {
                if enabled {
                    bits |= bit;
                } else {
                    bits &= !bit;
                }
                changed = true;
            }
        }
        if changed {
            self.draft.hardware = (bits != 0).then_some(bits);
        }
        ui.horizontal(|ui| {
            if ui.button("Use shipped hardware").clicked() {
                self.draft.hardware = None;
            }
            if ui.button("No hardware").clicked() {
                self.draft.hardware = Some(0);
            }
            ui.small(format!("mask 0x{bits:02X}"));
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Solar level");
            let current = self
                .draft
                .solar_level
                .map_or_else(|| "Follow global".to_owned(), |level| level.to_string());
            egui::ComboBox::from_id_salt("override_solar")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.draft.solar_level, None, "Follow global");
                    for level in 0u8..=10 {
                        ui.selectable_value(
                            &mut self.draft.solar_level,
                            Some(level),
                            format!("Level {level}"),
                        );
                    }
                });
            ui.small("Boktai light sensor");
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Idle loop");
            ui.add(
                egui::TextEdit::singleline(&mut self.idle_input)
                    .hint_text("hex address, blank for shipped")
                    .desired_width(120.0),
            );
            if let Some(value) = parse_hex(&self.idle_input) {
                self.draft.idle_loop = Some(value);
            } else if self.idle_input.trim().is_empty() {
                self.draft.idle_loop = None;
            }
        });
        ui.checkbox(&mut self.draft.vba_bug, "VBA GPIO compatibility bug");
        ui.separator();
        self.bios_ui(ui);
    }

    fn gb_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Model");
            let current = self.draft.model.as_deref().unwrap_or("Auto");
            egui::ComboBox::from_id_salt("override_model")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.draft.model, None, "Auto");
                    for model in ["DMG", "MGB", "SGB", "SGB2", "CGB", "SCGB", "AGB"] {
                        ui.selectable_value(&mut self.draft.model, Some(model.to_owned()), model);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Memory bank controller");
            let current = self
                .draft
                .mbc
                .map_or_else(|| "Auto".to_owned(), |mbc| format!("{mbc} (0x{mbc:02X})"));
            egui::ComboBox::from_id_salt("override_mbc")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.draft.mbc, None, "Auto");
                    for (mbc, label) in [
                        (GB_MBC_AUTODETECT, "Auto"),
                        (0, "None"),
                        (1, "MBC1"),
                        (2, "MBC2"),
                        (3, "MBC3"),
                        (5, "MBC5"),
                        (6, "MBC6"),
                        (7, "MBC7"),
                        (0x10, "MMM01"),
                        (0x11, "HuC1"),
                        (0x12, "HuC3"),
                        (0x13, "Pocket Camera"),
                        (0x14, "TAMA5"),
                        (0x15, "M161"),
                        (0x103, "MBC3+RTC"),
                        (0x105, "MBC5+Rumble"),
                    ] {
                        if mbc == GB_MBC_AUTODETECT {
                            continue;
                        }
                        ui.selectable_value(&mut self.draft.mbc, Some(mbc), label);
                    }
                });
        });
        ui.separator();
        self.bios_ui(ui);
    }

    fn bios_ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Boot ROM for this cartridge");
        ui.horizontal(|ui| {
            let mut text = self.draft.bios.clone().unwrap_or_default();
            if ui
                .add(egui::TextEdit::singleline(&mut text).hint_text("global BIOS"))
                .changed()
            {
                self.draft.bios = (!text.trim().is_empty()).then(|| text.clone());
            }
            if ui.button("Browse…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("BIOS", &["bin", "rom"])
                    .add_filter("All files", &["*"])
                    .pick_file()
            {
                self.draft.bios = Some(path.to_string_lossy().into_owned());
            }
            if ui.button("Clear").clicked() {
                self.draft.bios = None;
            }
        });
    }

    /// Draws the window; applies the draft to `settings` on save and returns whether it changed.
    pub fn window(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
        _emulator: Option<&Rc<RefCell<Emulator>>>,
    ) -> bool {
        if !self.open {
            return false;
        }
        let mut open = self.open;
        let mut close = false;
        let mut changed = false;
        egui::Window::new("Overrides")
            .open(&mut open)
            .default_size([520.0, 360.0])
            .resizable(true)
            .show(ctx, |ui| {
                let Some(key) = self.key.clone() else {
                    ui.label("Open a ROM to edit its per-cartridge overrides.");
                    return;
                };
                ui.monospace(&key);
                ui.small("Values layer over the shipped override database and apply on reload.");
                ui.separator();
                if key.starts_with("gba:") {
                    self.gba_ui(ui);
                } else {
                    self.gb_ui(ui);
                }
                let key = key.as_str();
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Save and apply").clicked() {
                        if self.draft.is_empty() {
                            settings.clear_rom_override(key);
                        } else {
                            *settings.rom_override_mut(key) = self.draft.clone();
                        }
                        self.applied = true;
                        changed = true;
                        self.status = Some("saved; reloading the cartridge".to_owned());
                    }
                    if ui.button("Remove override").clicked() {
                        settings.clear_rom_override(key);
                        self.draft = RomOverride::default();
                        self.idle_input.clear();
                        self.applied = true;
                        changed = true;
                        self.status = Some("removed".to_owned());
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
                if let Some(status) = self.status.as_deref() {
                    ui.small(status);
                }
            });
        if close {
            open = false;
        }
        self.open = open;
        if changed {
            // Keep the dialog pointing at the same cartridge after a reload.
            if let Some(key) = self.key.clone() {
                self.draft = settings.rom_override(&key).cloned().unwrap_or_default();
            }
        }
        changed && self.applied
    }
}

/// Parses a `0x`-prefixed, `$`-prefixed or bare hexadecimal address.
#[must_use]
pub fn parse_hex(value: &str) -> Option<u32> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let digits = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .or_else(|| value.strip_prefix('$'))
        .unwrap_or(value);
    u32::from_str_radix(digits, 16).ok()
}

/// Smoke check: override keys, database layering and settings persistence.
pub fn smoke() -> Result<(), String> {
    let mut rom = vec![0u8; 0xC0];
    rom[3] = 0xEA;
    rom[0xAC..0xB0].copy_from_slice(b"AGFE");
    rom[0xB2] = 0x96;
    if rom_key(&rom).as_deref() != Some("gba:AGFE") {
        return Err("the GBA override key is wrong".to_owned());
    }
    let entry = RomOverride {
        save_type: Some("FLASH1M".to_owned()),
        hardware: Some(HW_RTC as u32),
        idle_loop: Some(0x0800_0000),
        vba_bug: true,
        ..RomOverride::default()
    };
    let override_ = gba_override_for("gba:AGFE", Some(&entry))
        .ok_or_else(|| "cannot build the GBA override".to_owned())?;
    if override_.save_type != SaveType::Flash1m
        || override_.hardware != HW_RTC
        || override_.idle_loop != 0x0800_0000
        || !override_.vba_bug_compat
    {
        return Err("the GBA override fields did not round trip".to_owned());
    }
    let gb_entry = RomOverride {
        model: Some("CGB".to_owned()),
        mbc: Some(0x103),
        ..RomOverride::default()
    };
    let override_ = gb_override_for("gb:00000000", Some(&gb_entry))
        .ok_or_else(|| "cannot build the GB override".to_owned())?;
    if override_.model != GbModel::Cgb || override_.mbc != 0x103 {
        return Err("the GB override fields did not round trip".to_owned());
    }
    let mut settings = Settings::default();
    *settings.rom_override_mut("gba:AGFE") = entry;
    *settings.rom_override_mut("gb:12345678") = RomOverride {
        model: Some("SGB2".to_owned()),
        mbc: Some(3),
        ..RomOverride::default()
    };
    let text = settings.to_ini();
    let parsed = Settings::parse(&text);
    if parsed.rom_override("gba:AGFE") != settings.rom_override("gba:AGFE")
        || parsed.rom_override("gb:12345678") != settings.rom_override("gb:12345678")
    {
        return Err("overrides did not survive the settings round trip".to_owned());
    }
    println!("overrides: save/load and database layering accepted");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_cartridges_and_layers_overrides() {
        let mut rom = vec![0u8; 0xC0];
        rom[3] = 0xEA;
        rom[0xAC..0xB0].copy_from_slice(b"AGFE");
        rom[0xB2] = 0x96;
        assert_eq!(rom_key(&rom).as_deref(), Some("gba:AGFE"));
        let entry = RomOverride {
            save_type: Some("SRAM".to_owned()),
            idle_loop: Some(0x0800_1234),
            ..RomOverride::default()
        };
        let override_ = gba_override_for("gba:AGFE", Some(&entry)).expect("GBA override");
        assert_eq!(override_.save_type, SaveType::Sram);
        assert_eq!(override_.idle_loop, 0x0800_1234);
    }
}
