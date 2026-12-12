//! Solar sensor and Game Pak motion sources (`Emulation > Solar sensor`,
//! `Tools > Game Pak sensors…`).
//!
//! The core seams are [`gba_core::LuminanceSource`] and [`gba_core::RotationSource`]; the
//! session installs one of each and this module forwards the UI state into them. The solar
//! mapping is the one the Qt frontend uses: level 0 is `0x16` and levels 1..=10 add
//! `GBA_LUX_LEVELS`, while `read_luminance` returns the inverted value the Boktai GPIO code
//! samples.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use eframe::egui;
use gba_core::{LuminanceSource, RotationSource};

use crate::settings::Settings;

/// `GBA_LUX_LEVELS` from `src/gba/cart/gpio.c`.
pub const GBA_LUX_LEVELS: [u16; 10] = [5, 11, 18, 27, 42, 62, 84, 109, 139, 183];

/// `GBA_DEFAULT_LUMINANCE`, the reading used when no source is installed.
pub const DEFAULT_LUMINANCE: u8 = 0xFF - 0x16;

/// The raw luminance a solar level produces.
///
/// The Qt frontend stores `0x16 + GBA_LUX_LEVELS[level - 1]` and its `sample` hook returns
/// `0xFF - value`, which is what the cartridge GPIO code samples.
#[must_use]
pub fn luminance_for_level(level: u8) -> u8 {
    let level = level.min(10);
    let mut value = 0x16u16;
    if level > 0 {
        value += GBA_LUX_LEVELS[level as usize - 1];
    }
    (0xFF - value.min(0xFF)) as u8
}

/// The solar level closest to a raw luminance, for display in the sensor window.
#[must_use]
pub fn level_for_luminance(luminance: u8) -> u8 {
    let value = (0xFF - luminance).saturating_sub(0x16);
    for (index, level) in GBA_LUX_LEVELS.iter().enumerate() {
        if u16::from(value) < *level {
            return index as u8;
        }
    }
    10
}

/// `GBALuminanceSource` over a shared level.
pub struct SolarSensor {
    level: Rc<Cell<u8>>,
    sample: Cell<u8>,
}

impl SolarSensor {
    /// Creates a source for `level` (`0..=10`).
    #[must_use]
    pub fn new(level: Rc<Cell<u8>>) -> Self {
        let sample = Cell::new(luminance_for_level(level.get()));
        Self { level, sample }
    }
}

impl LuminanceSource for SolarSensor {
    fn sample(&mut self) {
        self.sample.set(luminance_for_level(self.level.get()));
    }

    fn read_luminance(&mut self) -> u8 {
        self.sample.get()
    }
}

/// The tilt and gyroscope values the Game Pak sensors window edits.
///
/// Tilt is normalised to `-1.0..=1.0`; the source scales it by `0x1C000000`, the same divisor
/// the Qt sensor view uses when it displays the raw readings. The gyroscope is centred on zero
/// (the GPIO code adds `0x700` after shifting by 21 bits).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SensorState {
    /// Tilt around the X axis (`-1.0..=1.0`).
    pub tilt_x: f32,
    /// Tilt around the Y axis (`-1.0..=1.0`).
    pub tilt_y: f32,
    /// Rotation around the Z axis (`-1.0..=1.0`).
    pub gyro_z: f32,
}

impl SensorState {
    /// The raw fixed-point value for one normalised axis.
    #[must_use]
    pub fn raw(value: f32) -> i32 {
        (f64::from(value.clamp(-1.0, 1.0)) * 469_762_048.0) as i32
    }
}

/// `mRotationSource` over shared [`SensorState`].
pub struct TiltSource {
    state: Rc<RefCell<SensorState>>,
}

impl TiltSource {
    /// Creates a source reading `state`.
    #[must_use]
    pub fn new(state: Rc<RefCell<SensorState>>) -> Self {
        Self { state }
    }
}

impl RotationSource for TiltSource {
    fn read_tilt_x(&mut self) -> i32 {
        SensorState::raw(self.state.borrow().tilt_x)
    }

    fn read_tilt_y(&mut self) -> i32 {
        SensorState::raw(self.state.borrow().tilt_y)
    }

    fn read_gyro_z(&mut self) -> i32 {
        SensorState::raw(self.state.borrow().gyro_z)
    }
}

/// What the sensor window changed this pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SensorChanges {
    /// The solar level changed.
    pub solar: bool,
    /// One of the motion axes changed.
    pub rotation: bool,
}

/// `Tools > Game Pak sensors…`: light sensor plus tilt/gyro sliders.
#[derive(Default)]
pub struct SensorWindow {
    /// Whether the window is open.
    pub open: bool,
}

impl SensorWindow {
    /// Draws the window and reports which values changed.
    pub fn window(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
        gba: bool,
    ) -> SensorChanges {
        let mut open = self.open;
        let mut changes = SensorChanges::default();
        egui::Window::new("Game Pak sensors")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add_enabled_ui(gba, |ui| {
                    ui.label("Solar sensor (Boktai)");
                    let mut level = settings.solar_level.min(10);
                    if ui
                        .add(egui::Slider::new(&mut level, 0..=10).text("Brightness"))
                        .on_hover_text(format!(
                            "level {level}: luminance {:#04X}",
                            luminance_for_level(level)
                        ))
                        .changed()
                    {
                        settings.solar_level = level;
                        changes.solar = true;
                    }
                    ui.small(format!(
                        "Levels 0–10 map to the Qt {:#04X}..{:#04X} sensor readings (level {} now).",
                        luminance_for_level(0),
                        luminance_for_level(10),
                        level_for_luminance(luminance_for_level(level))
                    ));
                    ui.separator();
                    ui.label("Tilt sensor");
                    let mut tilt_x = settings.sensor_tilt_x;
                    let mut tilt_y = settings.sensor_tilt_y;
                    let mut gyro_z = settings.sensor_gyro_z;
                    if ui
                        .add(
                            egui::Slider::new(&mut tilt_x, -1.0..=1.0)
                                .text("Tilt X")
                                .fixed_decimals(2),
                        )
                        .changed()
                    {
                        settings.sensor_tilt_x = tilt_x;
                        changes.rotation = true;
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut tilt_y, -1.0..=1.0)
                                .text("Tilt Y")
                                .fixed_decimals(2),
                        )
                        .changed()
                    {
                        settings.sensor_tilt_y = tilt_y;
                        changes.rotation = true;
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut gyro_z, -1.0..=1.0)
                                .text("Gyro Z")
                                .fixed_decimals(2),
                        )
                        .changed()
                    {
                        settings.sensor_gyro_z = gyro_z;
                        changes.rotation = true;
                    }
                    ui.small("Hover this window and use the arrow keys for tilt, [ and ] for gyro.");
                    if ui.ui_contains_pointer() {
                        let (left, right, up, down, gyro_left, gyro_right) = ctx.input(|input| {
                            (
                                input.key_pressed(egui::Key::ArrowLeft),
                                input.key_pressed(egui::Key::ArrowRight),
                                input.key_pressed(egui::Key::ArrowUp),
                                input.key_pressed(egui::Key::ArrowDown),
                                input.key_pressed(egui::Key::OpenBracket),
                                input.key_pressed(egui::Key::CloseBracket),
                            )
                        });
                        let step = 0.02;
                        if left || right {
                            settings.sensor_tilt_x =
                                (settings.sensor_tilt_x + if right { step } else { -step })
                                    .clamp(-1.0, 1.0);
                            changes.rotation = true;
                        }
                        if up || down {
                            settings.sensor_tilt_y =
                                (settings.sensor_tilt_y + if up { step } else { -step })
                                    .clamp(-1.0, 1.0);
                            changes.rotation = true;
                        }
                        if gyro_left || gyro_right {
                            settings.sensor_gyro_z =
                                (settings.sensor_gyro_z + if gyro_right { step } else { -step })
                                    .clamp(-1.0, 1.0);
                            changes.rotation = true;
                        }
                    }
                });
                if !gba {
                    ui.separator();
                    ui.label("Solar, tilt and gyroscope sensors are Game Boy Advance features.");
                }
                ui.separator();
                ui.small("Values are saved and restored between runs.");
            });
        self.open = open;
        changes
    }
}

/// Smoke check: the installed sources answer with the UI values.
pub fn smoke() -> Result<(), String> {
    let mut rom = vec![0u8; 0x8000];
    rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    rom[0xAC..0xB0].copy_from_slice(b"AGFE");
    rom[0xB2] = 0x96;
    let mut emulator = crate::emulator::Emulator::from_rom_with_model(rom, None, None)?;
    if !emulator.set_solar_level(10) {
        return Err("the GBA session rejected the solar level".to_owned());
    }
    let luminance = emulator
        .luminance()
        .ok_or_else(|| "the GBA session returned no luminance".to_owned())?;
    if luminance != luminance_for_level(10) {
        return Err(format!(
            "solar level 10 read {luminance:#04X}, expected {:#04X}",
            luminance_for_level(10)
        ));
    }
    let state = SensorState {
        tilt_x: 0.5,
        tilt_y: -0.25,
        gyro_z: 0.125,
    };
    if !emulator.set_sensor_state(state) || emulator.sensor_state() != Some(state) {
        return Err("the GBA session did not keep the tilt/gyro readings".to_owned());
    }
    if luminance_for_level(0) != DEFAULT_LUMINANCE {
        return Err("solar level 0 does not match the default luminance".to_owned());
    }
    println!(
        "sensors: solar level 10 -> {luminance:#04X}, tilt/gyro source forwards the UI values"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luminance_matches_the_qt_levels() {
        assert_eq!(luminance_for_level(0), 0xE9);
        assert_eq!(luminance_for_level(1), 0xE4);
        assert_eq!(luminance_for_level(10), 0x32);
        assert_eq!(level_for_luminance(luminance_for_level(0)), 0);
        assert_eq!(level_for_luminance(luminance_for_level(6)), 6);
        assert_eq!(level_for_luminance(0), 10);
        assert_eq!(DEFAULT_LUMINANCE, 0xE9);
    }

    #[test]
    fn sources_forward_the_shared_state() {
        let level = Rc::new(Cell::new(4));
        let mut solar = SolarSensor::new(Rc::clone(&level));
        solar.sample();
        assert_eq!(solar.read_luminance(), luminance_for_level(4));
        level.set(9);
        solar.sample();
        assert_eq!(solar.read_luminance(), luminance_for_level(9));

        let state = Rc::new(RefCell::new(SensorState {
            tilt_x: 0.5,
            tilt_y: -0.25,
            gyro_z: 0.125,
        }));
        let mut tilt = TiltSource::new(Rc::clone(&state));
        assert_eq!(tilt.read_tilt_x(), 234_881_024);
        assert_eq!(tilt.read_tilt_y(), -117_440_512);
        assert_eq!(tilt.read_gyro_z(), 58_720_256);
    }
}
