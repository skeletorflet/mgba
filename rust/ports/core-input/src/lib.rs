#![forbid(unsafe_code)]
//! Rust port of mGBA's input mapping (`src/core/input.c`).
//!
//! Bindings are owned: a [`PlatformInfo`] names the platform and its input keys, and an
//! [`InputMap`] owns one binding table per map type (keyboard, controller, ...). Map types are
//! the same `uint32_t` identifiers the C uses (`'SDLK'`, `'SDLC'`, ...); each type gets the
//! section `"<platform>.input.<type as four chars>"` in the [`Configuration`].
//!
//! The C `mInputEnumerateHats` enumerates the axis table by mistake. The port enumerates the
//! hat table, which is what the function is documented to do; saving hats was always correct
//! and matches the C byte for byte. Likewise `TableClear` in the C leaves a stale size after
//! `mInputUnbindAllAxes`; the port resets it, so binding axes again starts from an empty table.
//!
//! Section names carry up to four raw type bytes. The port builds them as Unicode scalar
//! values, which only round-trips through a UTF-8 configuration for bytes below 0x80; mGBA's
//! own map types are ASCII (`"SDLK"`, `"SDLC"`, ...).

pub use mgba_util::configuration::Configuration;

/// Longest section name, matching `SECTION_NAME_MAX`.
pub const SECTION_NAME_MAX: usize = 128;
/// Longest key name, matching `KEY_NAME_MAX`.
pub const KEY_NAME_MAX: usize = 32;
/// Longest serialized key value, matching `KEY_VALUE_MAX`.
pub const KEY_VALUE_MAX: usize = 16;
/// Longest serialized axis name, matching `AXIS_INFO_MAX`.
pub const AXIS_INFO_MAX: usize = 12;

/// Hat direction bits, matching `enum mInputHat`.
pub mod hat {
    /// `M_INPUT_HAT_NEUTRAL`.
    pub const NEUTRAL: u32 = 0;
    /// `M_INPUT_HAT_UP`.
    pub const UP: u32 = 1;
    /// `M_INPUT_HAT_RIGHT`.
    pub const RIGHT: u32 = 2;
    /// `M_INPUT_HAT_DOWN`.
    pub const DOWN: u32 = 4;
    /// `M_INPUT_HAT_LEFT`.
    pub const LEFT: u32 = 8;
}

/// Bindings for one hat, matching `struct mInputHatBindings`.
///
/// Each field is an input index, or `-1` when the direction is unbound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HatBindings {
    pub up: i32,
    pub right: i32,
    pub down: i32,
    pub left: i32,
}

impl Default for HatBindings {
    fn default() -> Self {
        Self::UNBOUND
    }
}

impl HatBindings {
    /// All four directions unbound.
    pub const UNBOUND: Self = Self {
        up: -1,
        right: -1,
        down: -1,
        left: -1,
    };

    #[must_use]
    pub const fn new(up: i32, right: i32, down: i32, left: i32) -> Self {
        Self {
            up,
            right,
            down,
            left,
        }
    }
}

/// One axis binding, matching `struct mInputAxis`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputAxis {
    pub high_direction: i32,
    pub low_direction: i32,
    pub dead_high: i16,
    pub dead_low: i16,
}

impl InputAxis {
    #[must_use]
    pub const fn new(
        high_direction: i32,
        low_direction: i32,
        dead_high: i16,
        dead_low: i16,
    ) -> Self {
        Self {
            high_direction,
            low_direction,
            dead_high,
            dead_low,
        }
    }
}

/// Platform metadata used by an [`InputMap`], matching `struct mInputPlatformInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformInfo {
    pub platform_name: String,
    pub key_ids: Vec<String>,
    pub hat: HatBindings,
}

impl PlatformInfo {
    #[must_use]
    pub fn new<I, S>(platform_name: impl Into<String>, key_ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            platform_name: platform_name.into(),
            key_ids: key_ids.into_iter().map(Into::into).collect(),
            hat: HatBindings::UNBOUND,
        }
    }

    #[must_use]
    pub fn with_hat(mut self, hat: HatBindings) -> Self {
        self.hat = hat;
        self
    }

    #[must_use]
    pub fn n_keys(&self) -> usize {
        self.key_ids.len()
    }
}

/// Integer-keyed table used for axes, laid out like the C `Table` (`src/util/table.c`):
/// power-of-two buckets, insertion order within a bucket, swap-remove, growth by 4x when
/// `size >= buckets * 4`, and enumeration in bucket order. `get_mut` keeps in-place updates
/// (which `mInputBindAxis` relies on) from reordering entries.
struct AxisTable {
    buckets: Vec<Vec<(u32, InputAxis)>>,
    size: usize,
}

impl AxisTable {
    fn new(initial_size: usize) -> Self {
        let buckets = if initial_size < 2 {
            8
        } else if initial_size.is_power_of_two() {
            initial_size
        } else {
            initial_size.next_power_of_two()
        };
        Self {
            buckets: (0..buckets).map(|_| Vec::new()).collect(),
            size: 0,
        }
    }

    fn bucket(&self, key: u32) -> usize {
        key as usize & (self.buckets.len() - 1)
    }

    fn get(&self, key: u32) -> Option<&InputAxis> {
        self.buckets[self.bucket(key)]
            .iter()
            .find_map(|(stored, value)| (*stored == key).then_some(value))
    }

    fn get_mut(&mut self, key: u32) -> Option<&mut InputAxis> {
        let bucket = self.bucket(key);
        self.buckets[bucket]
            .iter_mut()
            .find_map(|(stored, value)| (*stored == key).then_some(value))
    }

    fn insert(&mut self, key: u32, value: InputAxis) {
        if self.size >= self.buckets.len() * 4 {
            self.rebuild();
        }
        let bucket = self.bucket(key);
        if let Some((_, stored)) = self.buckets[bucket]
            .iter_mut()
            .find(|(stored, _)| *stored == key)
        {
            *stored = value;
            return;
        }
        self.buckets[bucket].push((key, value));
        self.size += 1;
    }

    fn remove(&mut self, key: u32) {
        let bucket = self.bucket(key);
        if let Some(index) = self.buckets[bucket]
            .iter()
            .position(|(stored, _)| *stored == key)
        {
            self.buckets[bucket].swap_remove(index);
            self.size -= 1;
        }
    }

    fn clear(&mut self) {
        for bucket in &mut self.buckets {
            bucket.clear();
        }
        self.size = 0;
    }

    fn rebuild(&mut self) {
        let old = std::mem::take(&mut self.buckets);
        let new_size = old.len() * 4;
        self.buckets = (0..new_size).map(|_| Vec::new()).collect();
        for bucket in old {
            for (key, value) in bucket {
                self.buckets[key as usize & (new_size - 1)].push((key, value));
            }
        }
    }

    fn iter(&self) -> impl Iterator<Item = (u32, &InputAxis)> {
        self.buckets
            .iter()
            .flat_map(|bucket| bucket.iter().map(|(key, value)| (*key, value)))
    }
}

struct MapImpl {
    type_: u32,
    keys: Vec<i32>,
    axes: AxisTable,
    hats: Vec<HatBindings>,
}

impl MapImpl {
    fn new(type_: u32, n_keys: usize) -> Self {
        Self {
            type_,
            keys: vec![-1; n_keys],
            axes: AxisTable::new(2),
            hats: Vec::new(),
        }
    }
}

/// A set of input maps, matching `struct mInputMap`.
pub struct InputMap {
    maps: Vec<Option<MapImpl>>,
    info: PlatformInfo,
}

impl InputMap {
    /// C `mInputMapInit`.
    #[must_use]
    pub fn new(info: PlatformInfo) -> Self {
        Self {
            maps: Vec::new(),
            info,
        }
    }

    /// C `mInputMapDeinit`; drops every map.
    pub fn deinit(&mut self) {
        self.maps.clear();
    }

    #[must_use]
    pub fn info(&self) -> &PlatformInfo {
        &self.info
    }

    fn lookup(&self, type_: u32) -> Option<&MapImpl> {
        self.maps.iter().flatten().find(|map| map.type_ == type_)
    }

    fn lookup_mut(&mut self, type_: u32) -> Option<&mut MapImpl> {
        self.maps
            .iter_mut()
            .flatten()
            .find(|map| map.type_ == type_)
    }

    /// C `_guaranteeMap`: finds the map for `type_`, reusing a slot whose type is zero or
    /// growing the slot array (doubling, like the C realloc) with an empty tail.
    fn guarantee(&mut self, type_: u32) -> &mut MapImpl {
        if let Some(index) = self
            .maps
            .iter()
            .position(|map| map.as_ref().is_some_and(|map| map.type_ == type_))
        {
            return self.maps[index].as_mut().expect("occupied slot");
        }

        let n_keys = self.info.n_keys();
        if self.maps.is_empty() {
            self.maps.push(Some(MapImpl::new(type_, n_keys)));
            return self.maps[0].as_mut().expect("fresh slot");
        }

        if let Some(index) = self
            .maps
            .iter()
            .position(|map| map.as_ref().is_none_or(|map| map.type_ == 0))
        {
            self.maps[index] = Some(MapImpl::new(type_, n_keys));
            return self.maps[index].as_mut().expect("reused slot");
        }

        let old = self.maps.len();
        self.maps.resize_with(old * 2, || None);
        self.maps[old] = Some(MapImpl::new(type_, n_keys));
        self.maps[old].as_mut().expect("grown slot")
    }

    /// C `mInputMapKey`: the first input index bound to `key`, or `-1`.
    #[must_use]
    pub fn key(&self, type_: u32, key: i32) -> i32 {
        let Some(map) = self.lookup(type_) else {
            return -1;
        };
        map.keys
            .iter()
            .position(|&binding| binding == key)
            .map_or(-1, |index| index as i32)
    }

    /// C `mInputMapKeyBits`: maps a bitfield of keys to a bitfield of inputs.
    #[must_use]
    pub fn key_bits(&self, type_: u32, bits: u32, offset: u32) -> i32 {
        let mut keys = 0;
        let mut bits = bits;
        let mut offset = offset;
        while bits != 0 {
            if bits & 1 != 0 {
                let key = self.key(type_, offset as i32);
                if key != -1 {
                    keys |= 1i32.wrapping_shl(key as u32);
                }
            }
            bits >>= 1;
            offset = offset.wrapping_add(1);
        }
        keys
    }

    /// C `mInputBindKey`.
    pub fn bind_key(&mut self, type_: u32, key: i32, input: i32) {
        let n_keys = self.info.n_keys();
        let map = self.guarantee(type_);
        if input < 0 || input as usize >= n_keys {
            return;
        }
        map.keys[input as usize] = key;
    }

    /// C `mInputUnbindKey`.
    pub fn unbind_key(&mut self, type_: u32, input: i32) {
        let n_keys = self.info.n_keys();
        if input < 0 || input as usize >= n_keys {
            return;
        }
        if let Some(map) = self.lookup_mut(type_) {
            map.keys[input as usize] = -1;
        }
    }

    /// C `mInputUnbindAllKeys`.
    pub fn unbind_all_keys(&mut self, type_: u32) {
        if let Some(map) = self.lookup_mut(type_) {
            map.keys.fill(-1);
        }
    }

    /// C `mInputQueryBinding`.
    #[must_use]
    pub fn query_binding(&self, type_: u32, input: i32) -> i32 {
        if input < 0 || input as usize >= self.info.n_keys() {
            return -1;
        }
        let Some(map) = self.lookup(type_) else {
            return -1;
        };
        map.keys[input as usize]
    }

    /// C `mInputMapAxis`.
    #[must_use]
    pub fn map_axis(&self, type_: u32, axis: i32, value: i16) -> i32 {
        let Some(map) = self.lookup(type_) else {
            return -1;
        };
        let Some(description) = map.axes.get(axis as u32) else {
            return -1;
        };
        let state = if value < description.dead_low {
            -1
        } else if value > description.dead_high {
            1
        } else {
            0
        };
        if state > 0 {
            return description.high_direction;
        }
        if state < 0 {
            return description.low_direction;
        }
        -1
    }

    /// C `mInputMapAxisBit`.
    #[must_use]
    pub fn map_axis_bit(&self, type_: u32, axis: i32, value: i16) -> i32 {
        let bit = self.map_axis(type_, axis, value);
        if bit < 0 {
            return 0;
        }
        1i32.wrapping_shl(bit as u32)
    }

    /// C `mInputClearAxis`.
    #[must_use]
    pub fn clear_axis(&self, type_: u32, axis: i32, keys: i32) -> i32 {
        let Some(map) = self.lookup(type_) else {
            return keys;
        };
        let Some(description) = map.axes.get(axis as u32) else {
            return keys;
        };
        keys & !(1i32.wrapping_shl(description.high_direction as u32)
            | 1i32.wrapping_shl(description.low_direction as u32))
    }

    /// C `mInputBindAxis`, including the removal of the same directions from every other axis.
    pub fn bind_axis(&mut self, type_: u32, axis: i32, description: &InputAxis) {
        let high = description.high_direction;
        let low = description.low_direction;
        let map = self.guarantee(type_);
        let keys: Vec<u32> = map.axes.iter().map(|(key, _)| key).collect();
        for key in &keys {
            if let Some(existing) = map.axes.get_mut(*key) {
                if existing.high_direction == high {
                    existing.high_direction = -1;
                }
                if existing.low_direction == high {
                    existing.low_direction = -1;
                }
            }
        }
        for key in &keys {
            if let Some(existing) = map.axes.get_mut(*key) {
                if existing.high_direction == low {
                    existing.high_direction = -1;
                }
                if existing.low_direction == low {
                    existing.low_direction = -1;
                }
            }
        }
        map.axes.insert(axis as u32, *description);
    }

    /// C `mInputUnbindAxis`.
    pub fn unbind_axis(&mut self, type_: u32, axis: i32) {
        if let Some(map) = self.lookup_mut(type_) {
            map.axes.remove(axis as u32);
        }
    }

    /// C `mInputUnbindAllAxes`.
    pub fn unbind_all_axes(&mut self, type_: u32) {
        if let Some(map) = self.lookup_mut(type_) {
            map.axes.clear();
        }
    }

    /// C `mInputQueryAxis`.
    #[must_use]
    pub fn query_axis(&self, type_: u32, axis: i32) -> Option<&InputAxis> {
        self.lookup(type_).and_then(|map| map.axes.get(axis as u32))
    }

    /// C `mInputEnumerateAxes`, in the table's bucket order.
    pub fn enumerate_axes(&self, type_: u32, mut handler: impl FnMut(i32, &InputAxis)) {
        let Some(map) = self.lookup(type_) else {
            return;
        };
        for (axis, description) in map.axes.iter() {
            handler(axis as i32, description);
        }
    }

    /// C `mInputMapHat`: turns hat direction bits into input bits.
    #[must_use]
    pub fn map_hat(&self, type_: u32, id: i32, direction: u32) -> i32 {
        let Some(map) = self.lookup(type_) else {
            return 0;
        };
        if id < 0 || id as usize >= map.hats.len() {
            return 0;
        }
        let description = map.hats[id as usize];
        let mut mapping = 0;
        if direction & hat::UP != 0 && description.up >= 0 {
            mapping |= 1i32.wrapping_shl(description.up as u32);
        }
        if direction & hat::RIGHT != 0 && description.right >= 0 {
            mapping |= 1i32.wrapping_shl(description.right as u32);
        }
        if direction & hat::DOWN != 0 && description.down >= 0 {
            mapping |= 1i32.wrapping_shl(description.down as u32);
        }
        if direction & hat::LEFT != 0 && description.left >= 0 {
            mapping |= 1i32.wrapping_shl(description.left as u32);
        }
        mapping
    }

    /// C `mInputBindHat`.
    pub fn bind_hat(&mut self, type_: u32, id: i32, bindings: &HatBindings) {
        let map = self.guarantee(type_);
        if id < 0 {
            return;
        }
        while id as usize >= map.hats.len() {
            map.hats.push(HatBindings::UNBOUND);
        }
        map.hats[id as usize] = *bindings;
    }

    /// C `mInputQueryHat`.
    #[must_use]
    pub fn query_hat(&self, type_: u32, id: i32) -> Option<HatBindings> {
        let map = self.lookup(type_)?;
        if id < 0 || id as usize >= map.hats.len() {
            return None;
        }
        Some(map.hats[id as usize])
    }

    /// C `mInputUnbindHat`.
    pub fn unbind_hat(&mut self, type_: u32, id: i32) {
        let Some(map) = self.lookup_mut(type_) else {
            return;
        };
        if id < 0 || id as usize >= map.hats.len() {
            return;
        }
        map.hats[id as usize] = HatBindings::UNBOUND;
    }

    /// C `mInputUnbindAllHats`.
    pub fn unbind_all_hats(&mut self, type_: u32) {
        if let Some(map) = self.lookup_mut(type_) {
            map.hats.fill(HatBindings::UNBOUND);
        }
    }

    /// Enumerates the hats of a map in id order.
    ///
    /// The C `mInputEnumerateHats` walks the axis table with a hat callback (a type-confusion
    /// bug); this port walks the hat table as documented.
    pub fn enumerate_hats(&self, type_: u32, mut handler: impl FnMut(i32, &HatBindings)) {
        let Some(map) = self.lookup(type_) else {
            return;
        };
        for (id, bindings) in map.hats.iter().enumerate() {
            handler(id as i32, bindings);
        }
    }

    /// C `mInputMapLoad`.
    pub fn load(&mut self, type_: u32, config: &Configuration) -> bool {
        let section = make_section_name(&self.info.platform_name, type_);
        self.load_all(type_, &section, config)
    }

    /// C `mInputMapSave`.
    pub fn save(&self, type_: u32, config: &mut Configuration) {
        let section = make_section_name(&self.info.platform_name, type_);
        self.save_all(type_, &section, config);
    }

    /// C `mInputProfileLoad`.
    pub fn load_profile(&mut self, type_: u32, config: &Configuration, profile: &str) -> bool {
        let section = profile_section_name(&self.info.platform_name, profile);
        self.load_all(type_, &section, config)
    }

    /// C `mInputProfileSave`.
    pub fn save_profile(&self, type_: u32, config: &mut Configuration, profile: &str) {
        let section = profile_section_name(&self.info.platform_name, profile);
        self.save_all(type_, &section, config);
    }

    fn load_all(&mut self, type_: u32, section: &str, config: &Configuration) -> bool {
        if !config.has_section(section) {
            return false;
        }
        let key_ids = self.info.key_ids.clone();
        for (index, key_name) in key_ids.iter().enumerate() {
            self.load_key(type_, section, config, index as i32, key_name);
            self.load_axis(type_, section, config, index as i32, key_name);
        }
        let mut hat = 0;
        while self.load_hat(type_, section, config, hat) {
            hat += 1;
        }
        true
    }

    fn load_key(
        &mut self,
        type_: u32,
        section: &str,
        config: &Configuration,
        key: i32,
        key_name: &str,
    ) {
        let key_key = format_with_key_name("key", key_name, "");
        let Some(value) = get_int_value(config, section, &key_key) else {
            return;
        };
        self.bind_key(type_, value, key);
    }

    fn load_axis(
        &mut self,
        type_: u32,
        section: &str,
        config: &Configuration,
        direction: i32,
        axis_name: &str,
    ) {
        let value_key = format_with_key_name("axis", axis_name, "Value");
        let Some(value) = get_int_value(config, section, &value_key) else {
            return;
        };
        let axis_key = format_with_key_name("axis", axis_name, "Axis");
        let Some(str_value) = config.get(Some(section), &axis_key) else {
            return;
        };
        if str_value.is_empty() {
            return;
        }
        let Some(axis) = parse_c_ulong(&str_value.as_bytes()[1..]) else {
            return;
        };
        let axis = axis as i32;
        let mut real = self
            .query_axis(type_, axis)
            .copied()
            .unwrap_or(InputAxis::new(-1, -1, 0, 0));
        let first = str_value.as_bytes()[0];
        if first == b'+' {
            real.dead_high = value as i16;
            real.high_direction = direction;
        } else if first == b'-' {
            real.dead_low = value as i16;
            real.low_direction = direction;
        }
        self.bind_axis(type_, axis, &real);
    }

    fn load_hat(&mut self, type_: u32, section: &str, config: &Configuration, hat_id: i32) -> bool {
        let mut hat = HatBindings::UNBOUND;
        let mut found = false;
        let fields = [
            ("Up", &mut hat.up),
            ("Right", &mut hat.right),
            ("Down", &mut hat.down),
            ("Left", &mut hat.left),
        ];
        for (suffix, slot) in fields {
            let key = format!("hat{hat_id}{suffix}");
            if let Some(value) = get_int_value(config, section, &key) {
                *slot = value;
                found = true;
            }
        }
        if !found {
            return false;
        }
        self.bind_hat(type_, hat_id, &hat);
        true
    }

    fn save_all(&self, type_: u32, section: &str, config: &mut Configuration) {
        for (index, key_name) in self.info.key_ids.iter().enumerate() {
            save_key(self, type_, section, config, index as i32, key_name);
            clear_axis(section, config, key_name);
        }

        let Some(map) = self.lookup(type_) else {
            return;
        };
        for (axis, description) in map.axes.iter() {
            save_axis(&self.info, config, section, axis, description);
        }
        for (id, bindings) in map.hats.iter().enumerate() {
            save_hat(config, section, id as i32, bindings);
        }
    }
}

fn save_key(
    map: &InputMap,
    type_: u32,
    section: &str,
    config: &mut Configuration,
    key: i32,
    key_name: &str,
) {
    let key_key = format_with_key_name("key", key_name, "");
    let value = map.query_binding(type_, key);
    config.set(Some(section), &key_key, Some(&value.to_string()));
}

fn clear_axis(section: &str, config: &mut Configuration, axis_name: &str) {
    let value_key = format_with_key_name("axis", axis_name, "Value");
    config.clear_value(Some(section), &value_key);
    let axis_key = format_with_key_name("axis", axis_name, "Axis");
    config.clear_value(Some(section), &axis_key);
}

fn save_axis(
    info: &PlatformInfo,
    config: &mut Configuration,
    section: &str,
    axis: u32,
    description: &InputAxis,
) {
    if description.low_direction >= 0
        && let Some(key_name) = info.key_ids.get(description.low_direction as usize)
    {
        let value_key = format_with_key_name("axis", key_name, "Value");
        config.set_int(Some(section), &value_key, i32::from(description.dead_low));
        let axis_key = format_with_key_name("axis", key_name, "Axis");
        let axis_info = truncate_string(format!("-{axis}"), AXIS_INFO_MAX - 1);
        config.set(Some(section), &axis_key, Some(&axis_info));
    }
    if description.high_direction >= 0
        && let Some(key_name) = info.key_ids.get(description.high_direction as usize)
    {
        let value_key = format_with_key_name("axis", key_name, "Value");
        config.set_int(Some(section), &value_key, i32::from(description.dead_high));
        let axis_key = format_with_key_name("axis", key_name, "Axis");
        let axis_info = truncate_string(format!("+{axis}"), AXIS_INFO_MAX - 1);
        config.set(Some(section), &axis_key, Some(&axis_info));
    }
}

fn save_hat(config: &mut Configuration, section: &str, hat_id: i32, hat: &HatBindings) {
    let fields = [
        ("Up", hat.up),
        ("Right", hat.right),
        ("Down", hat.down),
        ("Left", hat.left),
    ];
    for (suffix, value) in fields {
        let key = format!("hat{hat_id}{suffix}");
        config.set(Some(section), &key, Some(&value.to_string()));
    }
}

/// C `mInputGetPreferredDeviceType`.
#[must_use]
pub fn get_preferred_device_type<'a>(
    config: &'a Configuration,
    platform_name: &str,
    type_: u32,
    player_id: i32,
) -> Option<&'a str> {
    let section = make_section_name(platform_name, type_);
    let key = format!("device{player_id}");
    config.get(Some(&section), &key)
}

/// C `mInputGetPreferredDeviceSerial`.
#[must_use]
pub fn get_preferred_device_serial<'a>(
    config: &'a Configuration,
    platform_name: &str,
    type_: u32,
    player_id: i32,
) -> Option<&'a str> {
    let section = make_section_name(platform_name, type_);
    let key = format!("deviceSerial{player_id}");
    config.get(Some(&section), &key)
}

/// C `mInputSetPreferredDeviceType`.
pub fn set_preferred_device_type(
    config: &mut Configuration,
    platform_name: &str,
    type_: u32,
    player_id: i32,
    device_type: &str,
) {
    let section = make_section_name(platform_name, type_);
    let key = format!("device{player_id}");
    config.set(Some(&section), &key, Some(device_type));
}

/// C `mInputSetPreferredDeviceSerial`.
pub fn set_preferred_device_serial(
    config: &mut Configuration,
    platform_name: &str,
    type_: u32,
    player_id: i32,
    serial: &str,
) {
    let section = make_section_name(platform_name, type_);
    let key = format!("deviceSerial{player_id}");
    config.set(Some(&section), &key, Some(serial));
}

/// C `mInputGetCustomValue`; the profile value wins over the regular section.
#[must_use]
pub fn get_custom_value<'a>(
    config: &'a Configuration,
    platform_name: &str,
    type_: u32,
    key: &str,
    profile: Option<&str>,
) -> Option<&'a str> {
    if let Some(profile) = profile {
        let section = profile_section_name(platform_name, profile);
        if let Some(value) = config.get(Some(&section), key) {
            return Some(value);
        }
    }
    let section = make_section_name(platform_name, type_);
    config.get(Some(&section), key)
}

/// C `mInputSetCustomValue`; writes the profile section first, then the regular section.
pub fn set_custom_value(
    config: &mut Configuration,
    platform_name: &str,
    type_: u32,
    key: &str,
    value: &str,
    profile: Option<&str>,
) {
    if let Some(profile) = profile {
        let section = profile_section_name(platform_name, profile);
        config.set(Some(&section), key, Some(value));
    }
    let section = make_section_name(platform_name, type_);
    config.set(Some(&section), key, Some(value));
}

/// C `_makeSectionName`: `"<platform>.input.<four type bytes>"`, truncated like `snprintf`.
#[must_use]
pub fn make_section_name(platform: &str, type_: u32) -> String {
    let mut name = String::new();
    name.push_str(platform);
    name.push_str(".input.");
    for shift in [24, 16, 8, 0] {
        let byte = (type_ >> shift) as u8;
        if byte == 0 {
            break;
        }
        push_byte(&mut name, byte);
    }
    truncate_string(name, SECTION_NAME_MAX - 1)
}

fn profile_section_name(platform: &str, profile: &str) -> String {
    let mut name = String::new();
    name.push_str(platform);
    name.push_str(".input-profile.");
    name.push_str(profile);
    truncate_string(name, SECTION_NAME_MAX - 1)
}

fn push_byte(text: &mut String, byte: u8) {
    if byte < 0x80 {
        text.push(char::from(byte));
    } else if let Some(character) = char::from_u32(u32::from(byte)) {
        text.push(character);
    }
}

fn truncate_string(mut text: String, max_bytes: usize) -> String {
    if text.len() > max_bytes {
        let mut end = max_bytes;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// C `snprintf(buffer, KEY_NAME_MAX, "%s%s%s", prefix, name, suffix)`.
fn format_with_key_name(prefix: &str, name: &str, suffix: &str) -> String {
    let mut key = String::with_capacity(KEY_NAME_MAX);
    key.push_str(prefix);
    key.push_str(name);
    key.push_str(suffix);
    truncate_string(key, KEY_NAME_MAX - 1)
}

/// C `_getIntValue`: base-10 `strtol` requiring the whole string to be consumed. With no
/// conversion, only an empty string yields a value (zero), matching `*end == '\0'`.
fn get_int_value(config: &Configuration, section: &str, key: &str) -> Option<i32> {
    parse_c_int(config.get(Some(section), key)?)
}

fn parse_c_int(value: &str) -> Option<i32> {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let negative = match bytes.get(index) {
        Some(b'+') => {
            index += 1;
            false
        }
        Some(b'-') => {
            index += 1;
            true
        }
        _ => false,
    };
    let digits = index;
    let mut magnitude: u64 = 0;
    let mut overflow = false;
    while let Some(&byte) = bytes.get(index) {
        if !byte.is_ascii_digit() {
            break;
        }
        magnitude = magnitude
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'));
        if magnitude > i32::MAX as u64 + 1 {
            overflow = true;
        }
        index += 1;
    }
    if index == digits {
        return bytes.is_empty().then_some(0);
    }
    if index != bytes.len() {
        return None;
    }
    let limit = i32::MAX as u64 + u64::from(negative);
    if overflow || magnitude > limit {
        return Some(if negative { i32::MIN } else { i32::MAX });
    }
    if negative {
        Some((magnitude as i64).wrapping_neg() as i32)
    } else {
        Some(magnitude as i32)
    }
}

/// C `strtoul` over the bytes after the sign character in `_loadAxis`: base 10, whole string,
/// saturating at `ULONG_MAX` (32-bit) and wrapping negated values like the C library.
fn parse_c_ulong(bytes: &[u8]) -> Option<u32> {
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let negative = match bytes.get(index) {
        Some(b'+') => {
            index += 1;
            false
        }
        Some(b'-') => {
            index += 1;
            true
        }
        _ => false,
    };
    let digits = index;
    let mut magnitude: u64 = 0;
    let mut overflow = false;
    while let Some(&byte) = bytes.get(index) {
        if !byte.is_ascii_digit() {
            break;
        }
        magnitude = magnitude
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'));
        if magnitude > u32::MAX as u64 {
            overflow = true;
        }
        index += 1;
    }
    if index == digits {
        return bytes.is_empty().then_some(0);
    }
    if index != bytes.len() {
        return None;
    }
    if overflow {
        return Some(u32::MAX);
    }
    Some(if negative {
        (magnitude as u32).wrapping_neg()
    } else {
        magnitude as u32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> PlatformInfo {
        PlatformInfo::new("gba", ["A", "B", "Select", "Start"])
    }

    #[test]
    fn section_names_match_the_c_format() {
        assert_eq!(make_section_name("gba", 0x53444C4B), "gba.input.SDLK");
        assert_eq!(make_section_name("gba", 0), "gba.input.");
        assert_eq!(
            make_section_name(&"p".repeat(200), 0x0102_0304),
            format!("{}.input.\u{1}\u{2}\u{3}\u{4}", "p".repeat(200))[..SECTION_NAME_MAX - 1]
                .to_string()
        );
    }

    #[test]
    fn int_values_follow_strtol() {
        assert_eq!(parse_c_int(""), Some(0));
        assert_eq!(parse_c_int("  42"), Some(42));
        assert_eq!(parse_c_int("-7"), Some(-7));
        assert_eq!(parse_c_int("12x"), None);
        assert_eq!(parse_c_int("   "), None);
        assert_eq!(parse_c_int("99999999999999999999"), Some(i32::MAX));
        assert_eq!(parse_c_int("-99999999999999999999"), Some(i32::MIN));
    }

    #[test]
    fn binds_and_queries() {
        let mut map = InputMap::new(info());
        map.bind_key(0x53444C4B, 65, 0);
        assert_eq!(map.key(0x53444C4B, 65), 0);
        assert_eq!(map.query_binding(0x53444C4B, 0), 65);
        map.unbind_key(0x53444C4B, 0);
        assert_eq!(map.query_binding(0x53444C4B, 0), -1);
    }
}
