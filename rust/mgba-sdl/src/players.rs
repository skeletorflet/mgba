//! Game controller lifecycle, sensors and rumble, ported from `sdl-events.c`.
//!
//! [`Players`] owns the SDL controller and joystick handles the way `struct mSDLEvents` owns its
//! `SDL_JoystickCombo` list. Controllers are opened at startup and again whenever SDL reports
//! `SDL_CONTROLLERDEVICEADDED`; `SDL_CONTROLLERDEVICEREMOVED` drops the matching instance. The
//! first opened controller is the one the rotation source samples and the rumble sink drives,
//! like the single `struct mSDLPlayer` the SDL frontend attaches.
//!
//! Sensors mirror `_mSDLRotationSample`: an accel/gyro capable controller is preferred, with the
//! raw joystick axes standing in for the tilt (`axisX`/`axisY`) and gyroscope inputs otherwise.
//! [`RotationConfig`] reads the same per-device keys as `mSDLJoystickLoad`
//! (`gba.input-profile.<GUID>.tiltAxisX` and friends) with the `gba.input.SDLB.*` fallback and
//! `_mSDLAttachPlayer`'s defaults.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use core_config::CoreConfig;
use core_interface::RumbleIntegrator;
use sdl2::Sdl;
use sdl2::controller::GameController;
use sdl2::joystick::Joystick;
use sdl2::sensor::SensorType;
use sdl2::{GameControllerSubsystem, JoystickSubsystem};

/// `GYRO_STEPS`: samples kept for the gyroscope angle history.
pub const GYRO_STEPS: usize = 100;
/// `RUMBLE_THRESHOLD`: levels below this never start or continue a rumble.
pub const RUMBLE_THRESHOLD: f32 = 1.0 / 128.0;
/// `SDL_GameControllerRumble` duration used by `_mSDLSetRumble`.
pub const RUMBLE_DURATION_MS: u32 = 67;

/// One opened joystick, with its optional game-controller view.
struct Player {
    instance_id: u32,
    controller: Option<GameController>,
    joystick: Option<Joystick>,
}

/// The controllers SDL has reported, in open order.
pub struct Players {
    game_controller: Option<GameControllerSubsystem>,
    joystick: Option<JoystickSubsystem>,
    players: Vec<Player>,
    /// Number of rumble requests handed to SDL; exercised by the peripheral tests.
    rumble_calls: u32,
}

impl Players {
    /// Opens every joystick SDL currently reports, like `mSDLInitEvents` opening them all.
    #[must_use]
    pub fn open(sdl: &Sdl) -> Self {
        let mut players = Self {
            game_controller: sdl.game_controller().ok(),
            joystick: sdl.joystick().ok(),
            players: Vec::new(),
            rumble_calls: 0,
        };
        let count = players
            .joystick
            .as_ref()
            .and_then(|joystick| joystick.num_joysticks().ok())
            .unwrap_or(0);
        for index in 0..count {
            players.open_index(index);
        }
        players
    }

    /// An empty set, for tests that drive the hotplug handlers themselves.
    #[must_use]
    pub fn empty(sdl: &Sdl) -> Self {
        Self {
            game_controller: sdl.game_controller().ok(),
            joystick: sdl.joystick().ok(),
            players: Vec::new(),
            rumble_calls: 0,
        }
    }

    /// `_mSDLOpenJoystick`: opens joystick `index` unless it is already tracked.
    ///
    /// Returns whether a new device was recorded.
    pub fn open_index(&mut self, index: u32) -> bool {
        let joystick = self
            .joystick
            .as_ref()
            .and_then(|subsystem| subsystem.open(index).ok());
        let controller = self
            .game_controller
            .as_ref()
            .and_then(|subsystem| subsystem.open(index).ok());
        if joystick.is_none() && controller.is_none() {
            return false;
        }
        let instance_id = match (&controller, &joystick) {
            (Some(controller), _) => controller.instance_id(),
            (_, Some(joystick)) => joystick.instance_id(),
            (None, None) => return false,
        };
        if self
            .players
            .iter()
            .any(|player| player.instance_id == instance_id)
        {
            return false;
        }
        if let Some(controller) = &controller {
            for sensor in [SensorType::Accelerometer, SensorType::Gyroscope] {
                if controller.has_sensor(sensor) && !controller.sensor_enabled(sensor) {
                    let _ = controller.sensor_set_enabled(sensor, true);
                }
            }
        }
        self.players.push(Player {
            instance_id,
            controller,
            joystick,
        });
        true
    }

    /// `SDL_CONTROLLERDEVICEADDED`: `index` is the joystick device index.
    pub fn device_added(&mut self, index: u32) -> bool {
        self.open_index(index)
    }

    /// `SDL_CONTROLLERDEVICEREMOVED`: `instance_id` is the joystick instance id.
    ///
    /// Dropping the handles closes them, the way `mSDLUpdateJoysticks` shifts the combo out of
    /// the list on removal.
    pub fn device_removed(&mut self, instance_id: u32) -> bool {
        let Some(position) = self
            .players
            .iter()
            .position(|player| player.instance_id == instance_id)
        else {
            return false;
        };
        self.players.remove(position);
        true
    }

    /// Number of tracked devices.
    #[must_use]
    pub fn len(&self) -> usize {
        self.players.len()
    }

    /// Whether SDL reported no controllers or joysticks.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.players.is_empty()
    }

    /// The instance ids of the tracked devices, in open order.
    #[must_use]
    pub fn instance_ids(&self) -> Vec<u32> {
        self.players
            .iter()
            .map(|player| player.instance_id)
            .collect()
    }

    /// Number of rumble requests passed to SDL (including ones the device rejected).
    #[must_use]
    pub fn rumble_calls(&self) -> u32 {
        self.rumble_calls
    }

    /// The first player's joystick GUID string, the `name` `mSDLJoystickLoad` builds its
    /// `gba.input-profile.<GUID>` section from.
    #[must_use]
    pub fn profile_guid(&self) -> Option<String> {
        Some(self.players.first()?.joystick.as_ref()?.guid().string())
    }

    /// The first player's raw axis count, `SDL_JoystickNumAxes`.
    #[must_use]
    pub fn num_axes(&self) -> i32 {
        self.players
            .first()
            .and_then(|player| player.joystick.as_ref())
            .and_then(|joystick| i32::try_from(joystick.num_axes()).ok())
            .unwrap_or(0)
    }

    /// The raw joystick axis value the rotation source reads (`SDL_JoystickGetAxis`).
    #[must_use]
    pub fn axis(&self, axis: i32) -> Option<i16> {
        let player = self.players.first()?;
        let joystick = player.joystick.as_ref()?;
        let axis = u32::try_from(axis).ok()?;
        joystick.axis(axis).ok()
    }

    /// Reads one three-axis sensor from the first controller, if it has one.
    pub fn sensor_data(&self, sensor: SensorType, out: &mut [f32; 3]) -> bool {
        let Some(controller) = self
            .players
            .first()
            .and_then(|player| player.controller.as_ref())
        else {
            return false;
        };
        if !controller.has_sensor(sensor) {
            return false;
        }
        controller.sensor_get_data(sensor, out).is_ok()
    }

    /// `SDL_JoystickUpdate` + `SDL_GameControllerUpdate`, as `_mSDLRotationSample` pumps before
    /// reading.
    pub fn update(&self) {
        if let Some(joystick) = &self.joystick {
            joystick.update();
        }
        if let Some(controller) = &self.game_controller {
            controller.update();
        }
    }

    /// `_mSDLSetRumble`: drives the first controller at `level`, returning whether SDL accepted
    /// the request (or whether any controller was present).
    pub fn set_rumble(&mut self, level: f32) -> bool {
        let Some(controller) = self
            .players
            .first_mut()
            .and_then(|player| player.controller.as_mut())
        else {
            return false;
        };
        self.rumble_calls = self.rumble_calls.wrapping_add(1);
        if !controller.has_rumble() {
            return false;
        }
        let intensity = (level.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
        controller
            .set_rumble(intensity, intensity, RUMBLE_DURATION_MS)
            .is_ok()
    }
}

/// The axis bindings `struct mSDLRotation` starts with and `mSDLJoystickLoad` overrides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotationConfig {
    /// Joystick axis read as tilt X, or `-1` when the accelerometer supplies it.
    pub axis_x: i32,
    /// Joystick axis read as tilt Y, or `-1` when the accelerometer supplies it.
    pub axis_y: i32,
    /// Joystick axis read as the gyroscope X angle.
    pub gyro_x: i32,
    /// Joystick axis read as the gyroscope Y angle.
    pub gyro_y: i32,
    /// Joystick axis read as the gyroscope rate, or `-1` for the angle derivative.
    pub gyro_z: i32,
    /// Scale applied to the accumulated gyroscope delta.
    pub gyro_sensitivity: f32,
}

impl Default for RotationConfig {
    fn default() -> Self {
        // `mSDLAttachPlayer`'s defaults.
        Self {
            axis_x: 2,
            axis_y: 3,
            gyro_x: 0,
            gyro_y: 1,
            gyro_z: -1,
            gyro_sensitivity: 2.2e9,
        }
    }
}

impl RotationConfig {
    /// `mSDLJoystickLoad`: the per-GUID custom values, then the `gba.input.SDLB` fallback.
    ///
    /// `profile` is the joystick GUID string; `num_axes` bounds the accepted axis indices as
    /// `SDL_JoystickNumAxes` does. A value for the profile section wins even when it is invalid,
    /// exactly like `mInputGetCustomValue` returning the profile string before the fallback.
    #[must_use]
    pub fn from_config(config: &CoreConfig, profile: Option<&str>, num_axes: i32) -> Self {
        let mut rotation = Self::default();
        if let Some(axis) = custom_axis(config, profile, "tiltAxisX", num_axes) {
            rotation.axis_x = axis;
        }
        if let Some(axis) = custom_axis(config, profile, "tiltAxisY", num_axes) {
            rotation.axis_y = axis;
        }
        if let Some(axis) = custom_axis(config, profile, "gyroAxisX", num_axes) {
            rotation.gyro_x = axis;
        }
        if let Some(axis) = custom_axis(config, profile, "gyroAxisY", num_axes) {
            rotation.gyro_y = axis;
        }
        if let Some(axis) = custom_axis(config, profile, "gyroAxisZ", num_axes) {
            rotation.gyro_z = axis;
        }
        if let Some(value) = custom_value(config, profile, "gyroSensitivity")
            && let Ok(sensitivity) = value.parse::<f32>()
        {
            rotation.gyro_sensitivity = sensitivity;
        }
        rotation
    }
}

/// `mInputGetCustomValue`: the profile section, then the binding-type section.
fn custom_value<'a>(config: &'a CoreConfig, profile: Option<&str>, key: &str) -> Option<&'a str> {
    if let Some(profile) = profile
        && let Some(value) = config.get_value(&format!("gba.input-profile.{profile}.{key}"))
    {
        return Some(value);
    }
    config.get_value(&format!("gba.input.SDLB.{key}"))
}

/// `mSDLJoystickLoad`'s `strtol(value, &end, 0)` plus the `0 <= axis < numAxes` check.
fn custom_axis(
    config: &CoreConfig,
    profile: Option<&str>,
    key: &str,
    num_axes: i32,
) -> Option<i32> {
    let value = custom_value(config, profile, key)?;
    parse_axis(value, num_axes)
}

fn parse_axis(value: &str, num_axes: i32) -> Option<i32> {
    // `strtol` skips leading whitespace and accepts hex (`0x`) and octal (`0`) prefixes; the
    // whole string must be consumed for the C code to accept the value.
    let digits = value.trim_start_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    let (digits, radix) = if let Some(rest) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        (rest, 16)
    } else if digits.len() > 1 && digits.starts_with('0') {
        (&digits[1..], 8)
    } else {
        (digits, 10)
    };
    let dimension = i64::from_str_radix(digits, radix).ok()?;
    let axis = i32::try_from(dimension).ok()?;
    (0..num_axes).contains(&axis).then_some(axis)
}

/// `struct mSDLRotation`: the rotation source installed on the GBA core.
pub struct Rotation {
    players: Rc<RefCell<Players>>,
    axis_x: i32,
    axis_y: i32,
    gyro_x: i32,
    gyro_y: i32,
    gyro_z: i32,
    gyro_sensitivity: f32,
    old_x: i16,
    old_y: i16,
    accel_x: f32,
    accel_y: f32,
    z_delta: f32,
    z_history: VecDeque<f32>,
}

impl Rotation {
    /// `mSDLAttachPlayer`'s rotation defaults.
    #[must_use]
    pub fn new(players: Rc<RefCell<Players>>) -> Self {
        Self::with_config(players, RotationConfig::default())
    }

    /// A rotation source with `mSDLJoystickLoad`'s per-device axis bindings.
    #[must_use]
    pub fn with_config(players: Rc<RefCell<Players>>, config: RotationConfig) -> Self {
        Self {
            players,
            axis_x: config.axis_x,
            axis_y: config.axis_y,
            gyro_x: config.gyro_x,
            gyro_y: config.gyro_y,
            gyro_z: config.gyro_z,
            gyro_sensitivity: config.gyro_sensitivity,
            old_x: 0,
            old_y: 0,
            accel_x: 0.0,
            accel_y: 0.0,
            z_delta: 0.0,
            z_history: VecDeque::with_capacity(GYRO_STEPS),
        }
    }

    fn read_tilt(players: &Players, axis: i32) -> i32 {
        players
            .axis(axis)
            .map_or(0, |value| i32::from(value) * 0x3800)
    }

    /// `_mSDLRotationSample`: refreshes the sensor state from SDL.
    pub fn sample_with(&mut self, players: &mut Players) {
        players.update();
        let mut accel = [0.0f32; 3];
        let has_accel = players.sensor_data(SensorType::Accelerometer, &mut accel);
        if has_accel {
            self.accel_x = accel[0];
            self.accel_y = accel[2];
            self.axis_x = -1;
            self.axis_y = -1;
        }
        let mut gyro = [0.0f32; 3];
        if players.sensor_data(SensorType::Gyroscope, &mut gyro) {
            self.z_delta = gyro[1] / -20.0;
            return;
        }

        if self.gyro_z >= 0 {
            self.z_delta = players.axis(self.gyro_z).map_or(0.0, f32::from) / 2.0e5;
            return;
        }

        let x = players.axis(self.gyro_x).unwrap_or(0);
        let y = players.axis(self.gyro_y).unwrap_or(0);
        let mut theta =
            f32::from(y).atan2(f32::from(x)) - f32::from(self.old_y).atan2(f32::from(self.old_x));
        if theta.is_nan() {
            theta = 0.0;
        } else if theta > std::f32::consts::PI {
            theta -= 2.0 * std::f32::consts::PI;
        } else if theta < -std::f32::consts::PI {
            theta += 2.0 * std::f32::consts::PI;
        }
        self.old_x = x;
        self.old_y = y;

        let old_z = if self.z_history.len() == GYRO_STEPS {
            self.z_history.pop_front().unwrap_or(0.0)
        } else {
            0.0
        };
        if self.z_history.len() == GYRO_STEPS {
            self.z_history.pop_front();
        }
        self.z_history.push_back(theta);
        self.z_delta += theta - old_z;
    }

    /// The tilt X reading after sampling.
    #[must_use]
    pub fn tilt_x_with(&self, players: &Players) -> i32 {
        if self.axis_x < 0 {
            (self.accel_x * -33_554_432.0) as i32
        } else {
            Self::read_tilt(players, self.axis_x)
        }
    }

    /// The tilt Y reading after sampling.
    #[must_use]
    pub fn tilt_y_with(&self, players: &Players) -> i32 {
        if self.axis_y < 0 {
            (self.accel_y * -33_554_432.0) as i32
        } else {
            Self::read_tilt(players, self.axis_y)
        }
    }

    /// The gyroscope Z reading after sampling.
    #[must_use]
    pub fn gyro_z_with(&self) -> i32 {
        (self.z_delta * self.gyro_sensitivity) as i32
    }
}

impl gba_core::RotationSource for Rotation {
    fn sample(&mut self) {
        let handle = Rc::clone(&self.players);
        let mut players = handle.borrow_mut();
        self.sample_with(&mut players);
    }

    fn read_tilt_x(&mut self) -> i32 {
        let players = self.players.borrow();
        self.tilt_x_with(&players)
    }

    fn read_tilt_y(&mut self) -> i32 {
        let players = self.players.borrow();
        self.tilt_y_with(&players)
    }

    fn read_gyro_z(&mut self) -> i32 {
        self.gyro_z_with()
    }
}

/// The rumble sink installed on the GBA core; `mRumbleIntegrator` feeds the SDL controller.
pub struct RumbleSink {
    players: Rc<RefCell<Players>>,
    integrator: RumbleIntegrator,
    active_level: Rc<RefCell<f32>>,
}

impl RumbleSink {
    #[must_use]
    pub fn new(players: Rc<RefCell<Players>>) -> Self {
        let active_level = Rc::new(RefCell::new(0.0f32));
        let sink_players = Rc::clone(&players);
        let sink_level = Rc::clone(&active_level);
        let integrator = RumbleIntegrator::with_rumble_callback(move |level: f32| {
            let previous = *sink_level.borrow();
            if previous > RUMBLE_THRESHOLD || level > RUMBLE_THRESHOLD {
                sink_players.borrow_mut().set_rumble(level);
            }
            *sink_level.borrow_mut() = level;
        });
        Self {
            players,
            integrator,
            active_level,
        }
    }

    /// The last level the integrator reported (`mSDLRumble::activeLevel`).
    #[must_use]
    pub fn active_level(&self) -> f32 {
        *self.active_level.borrow()
    }

    /// The players the sink drives.
    #[must_use]
    pub fn players(&self) -> &Rc<RefCell<Players>> {
        &self.players
    }
}

impl gba_core::Rumble for RumbleSink {
    fn set_rumble(&mut self, enable: bool, since_last: u32) {
        self.integrator.set_rumble(enable, since_last);
    }

    fn integrate(&mut self, period: u32) {
        self.integrator.integrate(period);
    }
}

/// The Game Boy rumble sink, driven by `gb_machine::Rumble`.
pub struct GbRumbleSink {
    integrator: RumbleIntegrator,
    active_level: Rc<RefCell<f32>>,
}

impl GbRumbleSink {
    #[must_use]
    pub fn new(players: Rc<RefCell<Players>>) -> Self {
        let active_level = Rc::new(RefCell::new(0.0f32));
        let sink_players = Rc::clone(&players);
        let sink_level = Rc::clone(&active_level);
        let integrator = RumbleIntegrator::with_rumble_callback(move |level: f32| {
            let previous = *sink_level.borrow();
            if previous > RUMBLE_THRESHOLD || level > RUMBLE_THRESHOLD {
                sink_players.borrow_mut().set_rumble(level);
            }
            *sink_level.borrow_mut() = level;
        });
        Self {
            integrator,
            active_level,
        }
    }

    /// The last integrated level.
    #[must_use]
    pub fn active_level(&self) -> f32 {
        *self.active_level.borrow()
    }
}

impl gb_machine::system::Rumble for GbRumbleSink {
    fn set_rumble(&mut self, enable: bool, since_last: u32) {
        self.integrator.set_rumble(enable, since_last);
    }

    fn integrate(&mut self, samples: u32) {
        self.integrator.integrate(samples);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_players() -> Players {
        Players {
            game_controller: None,
            joystick: None,
            players: Vec::new(),
            rumble_calls: 0,
        }
    }

    #[test]
    fn rotation_reads_axes_and_accumulates_gyro() {
        let players = no_players();
        let mut rotation = Rotation::new(Rc::new(RefCell::new(no_players())));
        assert_eq!(rotation.tilt_x_with(&players), 0);
        assert_eq!(rotation.gyro_z_with(), 0);

        rotation.axis_x = -1;
        rotation.accel_x = 1.0;
        assert_eq!(rotation.tilt_x_with(&players), -33_554_432);

        rotation.z_delta = 2.0;
        assert_eq!(rotation.gyro_z_with(), (2.0 * 2.2e9) as i32);
    }

    #[test]
    fn rotation_config_reads_the_device_profile_then_the_fallback() {
        let mut config = CoreConfig::new(Some("sdl"));
        config.set_override_value(
            "gba.input-profile.03000000000000000000000000000000.tiltAxisX",
            Some("5"),
        );
        config.set_override_value(
            "gba.input-profile.03000000000000000000000000000000.gyroAxisZ",
            Some("4"),
        );
        config.set_override_value("gba.input.SDLB.tiltAxisX", Some("4"));
        config.set_override_value("gba.input.SDLB.tiltAxisY", Some("0x1"));
        config.set_override_value("gba.input.SDLB.gyroAxisX", Some("2"));
        let rotation =
            RotationConfig::from_config(&config, Some("03000000000000000000000000000000"), 6);
        // Profile values win; unset keys fall back to `gba.input.SDLB`; the rest keep the
        // `_mSDLAttachPlayer` defaults.
        assert_eq!(rotation.axis_x, 5);
        assert_eq!(rotation.axis_y, 1);
        assert_eq!(rotation.gyro_x, 2);
        assert_eq!(rotation.gyro_y, 1);
        assert_eq!(rotation.gyro_z, 4);

        let fallback = RotationConfig::from_config(&config, None, 6);
        assert_eq!(fallback.axis_x, 4);
        assert_eq!(fallback.axis_y, 1);
        assert_eq!(fallback.gyro_z, -1);
    }

    #[test]
    fn rotation_config_rejects_out_of_range_and_malformed_axes() {
        let mut config = CoreConfig::new(Some("sdl"));
        config.set_override_value("gba.input-profile.abcd.tiltAxisX", Some("9"));
        config.set_override_value("gba.input-profile.abcd.tiltAxisY", Some("-1"));
        config.set_override_value("gba.input.SDLB.tiltAxisX", Some("3"));
        config.set_override_value("gba.input.SDLB.tiltAxisY", Some("3"));
        config.set_override_value("gba.input.SDLB.gyroAxisX", Some("2x"));
        config.set_override_value("gba.input.SDLB.gyroAxisY", Some(""));
        let rotation = RotationConfig::from_config(&config, Some("abcd"), 4);
        // An invalid profile value shadows the fallback, as `mInputGetCustomValue` returns the
        // profile string first; the malformed/empty values keep the defaults.
        assert_eq!(rotation.axis_x, 2);
        assert_eq!(rotation.axis_y, 3);
        assert_eq!(rotation.gyro_x, 0);
        assert_eq!(rotation.gyro_y, 1);
    }

    #[test]
    fn rumble_threshold_matches_sdl_events() {
        use gba_core::Rumble as _;

        let players = Rc::new(RefCell::new(no_players()));
        let mut sink = RumbleSink::new(Rc::clone(&players));
        // No controller: integration still runs and reports the level.
        sink.set_rumble(true, 100);
        sink.integrate(280_896);
        assert!(sink.active_level() > 0.0);
        assert_eq!(players.borrow().rumble_calls(), 0);
    }
}
