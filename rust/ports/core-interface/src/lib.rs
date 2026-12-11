#![forbid(unsafe_code)]
//! Rust port of the RTC and rumble parts of mGBA's `src/core/interface.c`.
//!
//! [`RtcGenericSource`] mirrors `mRTCGenericSource`: it decides which unix time a core sees,
//! either the host wall clock, a fixed value, an epoch advanced by the core's frame counter,
//! a wall-clock offset, or a caller-supplied [`RtcCustom`] source. Its serialized state is a
//! [`RtcGenericState`] header followed by an optional custom payload.
//!
//! [`RumbleIntegrator`] mirrors `mRumbleIntegrator` and turns enable/since-last intervals into
//! the fraction of time a rumble motor was on, which a platform forwards to the host.

use std::time::{SystemTime, UNIX_EPOCH};

/// First override value reserved for custom RTC sources (`RTC_CUSTOM_START`).
pub const RTC_CUSTOM_START: i32 = 0x1000;

/// The generic RTC override, mirroring `enum mRTCGenericType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtcOverride {
    /// Defer to the host wall clock.
    NoOverride,
    /// A fixed unix time derived from the stored millisecond value.
    Fixed,
    /// An epoch advanced by the core's frame counter.
    FakeEpoch,
    /// The host wall clock plus the stored millisecond value.
    WallclockOffset,
    /// Defer to a custom source; the payload keeps the raw type value so unknown values
    /// survive a serialize/deserialize round trip.
    Custom(i32),
}

impl RtcOverride {
    /// Interprets a raw `mRTCGenericType`; values outside the built-in set become [`Custom`].
    #[must_use]
    pub fn from_raw(raw: i32) -> Self {
        match raw {
            0 => Self::NoOverride,
            1 => Self::Fixed,
            2 => Self::FakeEpoch,
            3 => Self::WallclockOffset,
            other => Self::Custom(other),
        }
    }

    /// The raw `mRTCGenericType` value stored in saved states.
    #[must_use]
    pub fn to_raw(self) -> i32 {
        match self {
            Self::NoOverride => 0,
            Self::Fixed => 1,
            Self::FakeEpoch => 2,
            Self::WallclockOffset => 3,
            Self::Custom(raw) => raw,
        }
    }

    /// Whether this is a custom source, i.e. the C `default` switch arm.
    #[must_use]
    pub fn is_custom(self) -> bool {
        matches!(self, Self::Custom(_))
    }
}

/// The core counters the fake-epoch RTC mode advances with.
pub trait CoreClock {
    fn frame_counter(&self) -> u32;
    fn frame_cycles(&self) -> i32;
    fn frequency(&self) -> i32;
}

/// A caller-supplied RTC source, mirroring the `struct mRTCSource` a `mRTCGenericSource`
/// may point at.
///
/// Returning `None` from a method models the corresponding C callback being `NULL`.
pub trait RtcCustom {
    /// Called by [`RtcGenericSource::sample`] for custom overrides.
    fn sample(&mut self) {}

    /// The source's unix time; `None` falls back to the host wall clock.
    fn unix_time(&mut self) -> Option<i64> {
        None
    }

    /// Extra state appended after the generic header; `None` appends nothing.
    fn serialize(&mut self) -> Option<Vec<u8>> {
        None
    }

    /// Restores the extra state; returning `false` aborts the whole deserialization.
    fn deserialize(&mut self, _payload: &[u8]) -> bool {
        true
    }
}

/// The serialized `mRTCGenericState`, always the first 16 bytes of the RTC extdata item.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RtcGenericState {
    pub r#type: i32,
    pub padding: i32,
    pub value: i64,
}

impl RtcGenericState {
    /// `sizeof(struct mRTCGenericState)`.
    pub const SIZE: usize = 16;

    /// The native byte layout the C original writes with a plain `memcpy`.
    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::SIZE] {
        let mut bytes = [0u8; Self::SIZE];
        bytes[..4].copy_from_slice(&self.r#type.to_ne_bytes());
        bytes[4..8].copy_from_slice(&self.padding.to_ne_bytes());
        bytes[8..].copy_from_slice(&self.value.to_ne_bytes());
        bytes
    }

    /// Reads a state header, or `None` when the item is shorter than the header.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes = bytes.get(..Self::SIZE)?;
        Some(Self {
            r#type: i32::from_ne_bytes(bytes[..4].try_into().ok()?),
            padding: i32::from_ne_bytes(bytes[4..8].try_into().ok()?),
            value: i64::from_ne_bytes(bytes[8..].try_into().ok()?),
        })
    }
}

/// The current host unix time in seconds, the equivalent of C's `time(0)`.
fn wallclock() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_secs() as i64,
        Err(error) => -(error.duration().as_secs() as i64),
    }
}

/// Rust port of `struct mRTCGenericSource`.
pub struct RtcGenericSource<'a> {
    /// The override currently in effect.
    pub r#override: RtcOverride,
    /// The millisecond value used by [`RtcOverride::Fixed`], [`RtcOverride::FakeEpoch`] and
    /// [`RtcOverride::WallclockOffset`].
    pub value: i64,
    /// The custom source consulted for custom overrides.
    pub custom: Option<&'a mut dyn RtcCustom>,
    core: &'a dyn CoreClock,
}

impl<'a> RtcGenericSource<'a> {
    /// Creates a source in the `RTC_NO_OVERRIDE` state with no custom source, like
    /// `mRTCGenericSourceInit`.
    #[must_use]
    pub fn new(core: &'a dyn CoreClock) -> Self {
        Self {
            r#override: RtcOverride::NoOverride,
            value: 0,
            custom: None,
            core,
        }
    }

    /// Creates a source that already points at a custom RTC source.
    #[must_use]
    pub fn with_custom(core: &'a dyn CoreClock, custom: &'a mut dyn RtcCustom) -> Self {
        Self {
            r#override: RtcOverride::NoOverride,
            value: 0,
            custom: Some(custom),
            core,
        }
    }

    /// `_rtcGenericSample`: only custom overrides forward to the custom source.
    pub fn sample(&mut self) {
        if self.r#override.is_custom()
            && let Some(custom) = self.custom.as_deref_mut()
        {
            custom.sample();
        }
    }

    /// `_rtcGenericCallback`: the unix time the core should see.
    pub fn unix_time(&mut self) -> i64 {
        match self.r#override {
            RtcOverride::NoOverride => wallclock(),
            RtcOverride::Fixed => self.value / 1000,
            RtcOverride::FakeEpoch => {
                let frames = i64::from(self.core.frame_counter());
                let cycles = i64::from(self.core.frame_cycles());
                let frequency = i64::from(self.core.frequency());
                (self.value + frames * (cycles * 1000) / frequency) / 1000
            }
            RtcOverride::WallclockOffset => wallclock() + self.value / 1000,
            RtcOverride::Custom(_) => {
                if let Some(custom) = self.custom.as_deref_mut()
                    && let Some(time) = custom.unix_time()
                {
                    return time;
                }
                wallclock()
            }
        }
    }

    /// `_rtcGenericSerialize`: the generic header followed by the custom payload, if any.
    pub fn serialize(&mut self) -> Vec<u8> {
        let payload = if self.r#override.to_raw() >= RTC_CUSTOM_START {
            self.custom.as_deref_mut().and_then(|custom| custom.serialize())
        } else {
            None
        };
        let state = RtcGenericState {
            r#type: self.r#override.to_raw(),
            padding: 0,
            value: self.value,
        };
        let mut bytes = Vec::with_capacity(RtcGenericState::SIZE + payload.as_ref().map_or(0, Vec::len));
        bytes.extend_from_slice(&state.to_bytes());
        if let Some(payload) = payload {
            bytes.extend_from_slice(&payload);
        }
        bytes
    }

    /// `_rtcGenericDeserialize`: restores the header (and custom payload) or reports a
    /// malformed item. The override and value are only replaced on success.
    pub fn deserialize(&mut self, item: &[u8]) -> bool {
        let Some(state) = RtcGenericState::from_bytes(item) else {
            return false;
        };
        if state.r#type >= RTC_CUSTOM_START {
            let Some(custom) = self.custom.as_deref_mut() else {
                return false;
            };
            if !custom.deserialize(&item[RtcGenericState::SIZE..]) {
                return false;
            }
        }
        self.value = state.value;
        self.r#override = RtcOverride::from_raw(state.r#type);
        true
    }
}

/// Callback a platform supplies for the integrated rumble level, mirroring the float
/// `setRumble` member of `struct mRumbleIntegrator`.
type RumbleCallback = Box<dyn FnMut(f32)>;

/// Rust port of `struct mRumbleIntegrator`.
pub struct RumbleIntegrator {
    /// Whether rumble was last reported as enabled.
    pub state: bool,
    /// Milliseconds rumble was enabled during the current period.
    pub time_on: u32,
    /// Total milliseconds elapsed during the current period.
    pub total_time: u32,
    set_rumble: Option<RumbleCallback>,
}

impl RumbleIntegrator {
    /// Creates an integrator with no rumble callback, like `mRumbleIntegratorInit` followed
    /// by a caller that has not yet installed `setRumble`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: false,
            time_on: 0,
            total_time: 0,
            set_rumble: None,
        }
    }

    /// Creates an integrator whose integrated level is reported to `callback`.
    #[must_use]
    pub fn with_rumble_callback(callback: impl FnMut(f32) + 'static) -> Self {
        let mut integrator = Self::new();
        integrator.set_rumble_callback(callback);
        integrator
    }

    /// Installs or replaces the callback that receives the integrated rumble level.
    pub fn set_rumble_callback(&mut self, callback: impl FnMut(f32) + 'static) {
        self.set_rumble = Some(Box::new(callback));
    }

    /// `_mRumbleIntegratorReset`: starts a new period in the given enable state.
    pub fn reset(&mut self, enable: bool) {
        self.state = enable;
        self.time_on = 0;
        self.total_time = 0;
    }

    /// `mRumbleIntegratorReset`: starts a new period disabled.
    pub fn reset_disabled(&mut self) {
        self.reset(false);
    }

    /// `_mRumbleIntegratorSetRumble`: credits `since_last` milliseconds to the period and
    /// adopts the new enable state.
    pub fn set_rumble(&mut self, enable: bool, since_last: u32) {
        if self.state {
            self.time_on = self.time_on.wrapping_add(since_last);
        }
        self.total_time = self.total_time.wrapping_add(since_last);
        self.state = enable;
    }

    /// `_mRumbleIntegratorIntegrate`: closes the period, reporting the fraction of time rumble
    /// was on (clamped to `1.0`) before clearing the counters.
    pub fn integrate(&mut self, period: u32) {
        if period == 0 {
            return;
        }
        if self.state {
            self.time_on = self.time_on.wrapping_add(period.wrapping_sub(self.total_time));
        }
        let level = (self.time_on as f32 / period as f32).min(1.0);
        if let Some(callback) = &mut self.set_rumble {
            callback(level);
        }
        self.total_time = 0;
        self.time_on = 0;
    }
}

impl Default for RumbleIntegrator {
    fn default() -> Self {
        Self::new()
    }
}
