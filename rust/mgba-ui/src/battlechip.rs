//! BattleChip Gate serial device (`Tools > BattleChip Gate…`).
//!
//! The ported [`gba_battlechip`] driver answers the Mega Man Battle Network gate handshake.
//! The panel edits the flavor and chip ID, installs the driver on the GBA serial unit and keeps
//! those values in the settings file. Only one serial driver can be attached at a time, so
//! attaching a gate detaches Dolphin/Game Boy Player and a running link session is left alone.

use eframe::egui;
use gba_battlechip::{BattlechipGate, Flavor};

use crate::settings::Settings;

/// `Tools > BattleChip Gate…` state.
#[derive(Default)]
pub struct BattlechipPanel {
    /// Whether the window is open.
    pub open: bool,
    /// The last attach/detach result.
    pub status: String,
}

/// What the panel asks the application to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BattlechipCommand {
    /// Nothing this pass.
    #[default]
    None,
    /// Install the configured gate.
    Attach,
    /// Remove the gate.
    Detach,
}

/// The flavor labels in `enum GBASIOBattleChipGateFlavor` order.
pub const FLAVORS: [(Flavor, &str); 4] = [
    (Flavor::BattlechipGate, "BattleChip Gate"),
    (Flavor::ProgressGate, "Progress Gate"),
    (Flavor::BeastLinkGate, "Beast Link Gate"),
    (Flavor::BeastLinkGateUs, "Beast Link Gate (US)"),
];

impl BattlechipPanel {
    /// Draws the window and reports the requested change.
    pub fn window(
        &mut self,
        ctx: &egui::Context,
        gba: bool,
        settings: &mut Settings,
        attached: bool,
    ) -> BattlechipCommand {
        let mut open = self.open;
        let mut command = BattlechipCommand::None;
        egui::Window::new("BattleChip Gate")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add_enabled_ui(gba, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Flavor");
                        let current = Flavor::from_bits(settings.battlechip_flavor);
                        egui::ComboBox::from_id_salt("battlechip_flavor")
                            .selected_text(
                                FLAVORS
                                    .iter()
                                    .find(|(flavor, _)| *flavor == current)
                                    .map_or("BattleChip Gate", |(_, label)| label),
                            )
                            .show_ui(ui, |ui| {
                                for (flavor, label) in FLAVORS {
                                    ui.selectable_value(
                                        &mut settings.battlechip_flavor,
                                        flavor.bits(),
                                        label,
                                    );
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Chip ID");
                        ui.add(
                            egui::DragValue::new(&mut settings.battlechip_chip_id)
                                .range(0..=u16::MAX)
                                .speed(1.0),
                        );
                        ui.small(format!("0x{:04X}", settings.battlechip_chip_id));
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if attached {
                            if ui.button("Detach").clicked() {
                                command = BattlechipCommand::Detach;
                            }
                        } else if ui.button("Attach").clicked() {
                            command = BattlechipCommand::Attach;
                        }
                        ui.label(if attached {
                            egui::RichText::new("attached").color(egui::Color32::LIGHT_GREEN)
                        } else {
                            egui::RichText::new("detached").weak()
                        });
                    });
                    ui.small(
                        "The gate answers multiplayer transfers in normal-32 and multiplayer mode.",
                    );
                    ui.small(
                        "Dolphin and the Game Boy Player are detached when a gate is attached.",
                    );
                });
                if !gba {
                    ui.separator();
                    ui.label("The BattleChip Gate is a Game Boy Advance serial device.");
                }
                if !self.status.is_empty() {
                    ui.separator();
                    ui.label(&self.status);
                }
                ui.separator();
                ui.small("Flavor and chip ID are saved and restored between runs.");
            });
        self.open = open;
        command
    }
}

/// Builds a configured gate.
#[must_use]
pub fn build(settings: &Settings) -> BattlechipGate {
    let mut gate = BattlechipGate::create();
    gate.set_flavor(Flavor::from_bits(settings.battlechip_flavor));
    gate.set_chip_id(settings.battlechip_chip_id);
    gate
}

/// Smoke check: configure, attach and detach the gate on a synthetic GBA.
pub fn smoke() -> Result<(), String> {
    let mut rom = vec![0u8; 0x8000];
    rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    rom[0xAC..0xB0].copy_from_slice(b"AGFE");
    rom[0xB2] = 0x96;
    let mut emulator = crate::emulator::Emulator::from_rom_with_model(rom, None, None)?;
    let settings = Settings {
        battlechip_flavor: Flavor::BeastLinkGate.bits(),
        battlechip_chip_id: 0x1234,
        ..Settings::default()
    };
    emulator.attach_battlechip(build(&settings))?;
    let (flavor, chip) = emulator
        .battlechip_status()
        .ok_or_else(|| "the gate did not attach".to_owned())?;
    if flavor != Flavor::BeastLinkGate || chip != 0x1234 {
        return Err(format!("the gate reported {flavor:?} / 0x{chip:04X}"));
    }
    emulator.detach_battlechip();
    if emulator.battlechip_status().is_some() {
        return Err("the gate did not detach".to_owned());
    }
    println!("battlechip: Beast Link Gate 0x1234 attach/detach ok");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gba() -> crate::emulator::Emulator {
        let mut rom = vec![0u8; 0x8000];
        rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
        rom[0xAC..0xB0].copy_from_slice(b"AGFE");
        rom[0xB2] = 0x96;
        crate::emulator::Emulator::from_rom_with_model(rom, None, None).expect("synthetic GBA")
    }

    #[test]
    fn attaches_and_detaches_the_driver() {
        let mut emulator = gba();
        let settings = Settings {
            battlechip_flavor: Flavor::ProgressGate.bits(),
            battlechip_chip_id: 0x1234,
            ..Settings::default()
        };
        emulator
            .attach_battlechip(build(&settings))
            .expect("the gate attaches");
        let (flavor, chip) = emulator.battlechip_status().expect("gate attached");
        assert_eq!(flavor, Flavor::ProgressGate);
        assert_eq!(chip, 0x1234);
        emulator.detach_battlechip();
        assert!(emulator.battlechip_status().is_none());
    }

    #[test]
    fn chip_id_and_flavor_round_trip_through_the_builder() {
        let settings = Settings {
            battlechip_flavor: Flavor::BeastLinkGateUs.bits(),
            battlechip_chip_id: 0xABCD,
            ..Settings::default()
        };
        let gate = build(&settings);
        assert_eq!(gate.flavor(), Flavor::BeastLinkGateUs);
        assert_eq!(gate.chip_id(), 0xABCD);
    }
}
