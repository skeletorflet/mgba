//! Rust port of `src/gba/sio/gbp.c`.
//!
//! The Game Boy Player driver answers 32-bit normal transfers with the fixed handshake
//! sequence a real GameCube uses, and mirrors the console's rumble state. [`update`] is the
//! per-frame detection path (`GBASIOPlayerUpdate`): it recognises the Game Boy Player boot
//! screen and installs the driver and key callback.

use gba_sio::{SioDriver, SioMode, SioRegister};

/// `_logoPalette`.
pub const LOGO_PALETTE: [u8; 128] = [
    0xDF, 0xFF, 0x0C, 0x64, 0x0C, 0xE4, 0x2D, 0xE4, 0x4E, 0x64, 0x4E, 0xE4, 0x6E, 0xE4, 0xAF, 0x68,
    0xB0, 0xE8, 0xD0, 0x68, 0xF0, 0x68, 0x11, 0x69, 0x11, 0xE9, 0x32, 0x6D, 0x32, 0xED, 0x73, 0xED,
    0x93, 0x6D, 0x94, 0xED, 0xB4, 0x6D, 0xD5, 0xF1, 0xF5, 0x71, 0xF6, 0xF1, 0x16, 0x72, 0x57, 0x72,
    0x57, 0xF6, 0x78, 0x76, 0x78, 0xF6, 0x99, 0xF6, 0xB9, 0xF6, 0xD9, 0x76, 0xDA, 0xF6, 0x1B, 0x7B,
    0x1B, 0xFB, 0x3C, 0xFB, 0x5C, 0x7B, 0x7D, 0x7B, 0x7D, 0xFF, 0x9D, 0x7F, 0xBE, 0x7F, 0xFF, 0x7F,
    0x2D, 0x64, 0x8E, 0x64, 0x8F, 0xE8, 0xF1, 0xE8, 0x52, 0x6D, 0x73, 0x6D, 0xB4, 0xF1, 0x16, 0xF2,
    0x37, 0x72, 0x98, 0x76, 0xFA, 0x7A, 0xFA, 0xFA, 0x5C, 0xFB, 0xBE, 0xFF, 0xDE, 0x7F, 0xFF, 0xFF,
    0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// `_logoHash`.
pub const LOGO_HASH: u32 = 0xEEDA_6963;

/// `_gbpTxData`.
pub const TX_DATA: [u32; 13] = [
    0x0000_494E,
    0x0000_494E,
    0xB6B1_494E,
    0xB6B1_544E,
    0xABB1_544E,
    0xABB1_4E45,
    0xB1BA_4E45,
    0xB1BA_4F44,
    0xB0BB_4F44,
    0xB0BB_8002,
    0x1000_0010,
    0x2000_0013,
    0x3000_0003,
];

/// `_gbpRead`: the key callback installed while the GBP is active.
#[must_use]
pub const fn read_keys(inputs_posted: u8) -> u16 {
    if inputs_posted == 2 { 0xF0 } else { 0 }
}

/// `hash32` from `src/util/hash.c`, used for the logo check.
#[must_use]
pub fn hash32(data: &[u8], seed: u32) -> u32 {
    const C1: u32 = 0xcc9e_2d51;
    const C2: u32 = 0x1b87_3593;

    let mut h1 = seed;
    let (chunks, tail) = data.as_chunks::<4>();
    for chunk in chunks {
        let mut k1 = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        k1 = k1.wrapping_mul(C1);
        k1 = k1.rotate_left(15);
        k1 = k1.wrapping_mul(C2);
        h1 ^= k1;
        h1 = h1.rotate_left(13);
        h1 = h1.wrapping_mul(5).wrapping_add(0xe654_6b64);
    }

    let mut k1 = 0u32;
    if let Some(&byte) = tail.get(2) {
        k1 ^= u32::from(byte) << 16;
    }
    if let Some(&byte) = tail.get(1) {
        k1 ^= u32::from(byte) << 8;
    }
    if let Some(&byte) = tail.first() {
        k1 ^= u32::from(byte);
        k1 = k1.wrapping_mul(C1);
        k1 = k1.rotate_left(15);
        k1 = k1.wrapping_mul(C2);
        h1 ^= k1;
    }

    h1 ^= data.len() as u32;
    h1 ^= h1 >> 16;
    h1 = h1.wrapping_mul(0x85eb_ca6b);
    h1 ^= h1 >> 13;
    h1 = h1.wrapping_mul(0xc2b2_ae35);
    h1 ^= h1 >> 16;
    h1
}

/// Murmur `hash32` over a `uint16_t` array, matching the C call `hash32(&vram[0x4000], 0x4000, 0)`
/// where `vram` is a `uint16_t*` (little-endian host).
#[must_use]
pub fn hash32_u16(data: &[u16], seed: u32) -> u32 {
    const C1: u32 = 0xcc9e_2d51;
    const C2: u32 = 0x1b87_3593;

    let bytes = |index: usize| -> u8 {
        let word = data[index / 2];
        if index.is_multiple_of(2) {
            word as u8
        } else {
            (word >> 8) as u8
        }
    };

    let len = data.len() * 2;
    let nblocks = len / 4;
    let mut h1 = seed;
    for block in 0..nblocks {
        let base = block * 4;
        let mut k1 = u32::from(bytes(base))
            | (u32::from(bytes(base + 1)) << 8)
            | (u32::from(bytes(base + 2)) << 16)
            | (u32::from(bytes(base + 3)) << 24);
        k1 = k1.wrapping_mul(C1);
        k1 = k1.rotate_left(15);
        k1 = k1.wrapping_mul(C2);
        h1 ^= k1;
        h1 = h1.rotate_left(13);
        h1 = h1.wrapping_mul(5).wrapping_add(0xe654_6b64);
    }

    let tail = nblocks * 4;
    let mut k1 = 0u32;
    if len & 3 >= 3 {
        k1 ^= u32::from(bytes(tail + 2)) << 16;
    }
    if len & 3 >= 2 {
        k1 ^= u32::from(bytes(tail + 1)) << 8;
    }
    if len & 3 >= 1 {
        k1 ^= u32::from(bytes(tail));
        k1 = k1.wrapping_mul(C1);
        k1 = k1.rotate_left(15);
        k1 = k1.wrapping_mul(C2);
        h1 ^= k1;
    }

    h1 ^= len as u32;
    h1 ^= h1 >> 16;
    h1 = h1.wrapping_mul(0x85eb_ca6b);
    h1 ^= h1 >> 13;
    h1 = h1.wrapping_mul(0xc2b2_ae35);
    h1 ^= h1 >> 16;
    h1
}

/// `GBASIOPlayerCheckScreen`: the boot palette (64 `uint16_t` entries compared byte-wise) and
/// the VRAM hash must both match.
#[must_use]
pub fn check_screen(palette: &[u16], vram: &[u16]) -> bool {
    if palette.len() < LOGO_PALETTE.len() / 2 {
        return false;
    }
    let (logo, _) = LOGO_PALETTE.as_chunks::<2>();
    for (index, expected) in logo.iter().enumerate() {
        let word = palette[index].to_le_bytes();
        if word != [expected[0], expected[1]] {
            return false;
        }
    }
    let Some(block) = vram.get(0x4000..0x4000 + 0x2000) else {
        return false;
    };
    hash32_u16(block, 0) == LOGO_HASH
}

/// [`check_screen`] over the machine's byte buffers.
///
/// The GBA palette and VRAM are byte arrays in the host; comparing the palette bytes directly is
/// what the C `memcmp` does on a little-endian host, and the hash can read the VRAM block without
/// first widening it to `u16`. This is the form a host should use in `Host::check_screen`.
#[must_use]
pub fn check_screen_bytes(palette: &[u8], vram: &[u8]) -> bool {
    let Some(logo) = palette.get(..LOGO_PALETTE.len()) else {
        return false;
    };
    if logo != LOGO_PALETTE.as_slice() {
        return false;
    }
    // `check_screen` hashes `vram[0x4000..0x6000]` as halfwords; as bytes that is 0x8000..0xC000.
    let Some(block) = vram.get(0x8000..0xC000) else {
        return false;
    };
    hash32(block, 0) == LOGO_HASH
}

/// The machine side of the driver.
///
/// This replaces `struct GBA*` plus `struct GBASIO` and the rumble source. `check_screen` is
/// [`check_screen`] applied to the machine's palette and VRAM; it is a method because the video
/// unit is a host object here.
pub trait Host {
    /// `GBASIOPlayerCheckScreen(&gba->video)`.
    fn check_screen(&self) -> bool;

    /// `gba->memory.hw.devices & HW_GB_PLAYER`.
    fn has_gb_player(&self) -> bool;

    /// Sets `HW_GB_PLAYER`.
    fn set_gb_player(&mut self);

    /// `++gba->sio.gbp.inputsPosted % 3`.
    fn inputs_posted(&self) -> u8;

    /// Overwrites `gba->sio.gbp.inputsPosted`.
    fn set_inputs_posted(&mut self, value: u8);

    /// `gba->keyCallback != NULL`.
    fn key_callback_present(&self) -> bool;

    /// `gba->keyCallback = &gba->sio.gbp.callback.d`, saving the old callback.
    fn install_key_callback(&mut self);

    /// `gba->keyCallback = gba->sio.gbp.oldCallback`.
    fn restore_key_callback(&mut self);

    /// `gba->sio.driver != NULL`.
    fn driver_attached(&self) -> bool;

    /// `GBASIOSetDriver(&gba->sio, &gba->sio.gbp.d)`.
    fn attach_player_driver(&mut self);

    /// `gba->sio.gbp.txPosition`.
    fn tx_position(&self) -> u8;

    /// Overwrites `gba->sio.gbp.txPosition`.
    fn set_tx_position(&mut self, value: u8);

    /// `gba->memory.io[register]`.
    fn read_io(&self, register: SioRegister) -> u16;

    /// `mTimingCurrentTime(&gba->timing)`.
    fn current_time(&self) -> i32;

    /// `gba->lastRumble`.
    fn last_rumble(&self) -> i32;

    /// Overwrites `gba->lastRumble`.
    fn set_last_rumble(&mut self, value: i32);

    /// `gba->rumble->setRumble(rumble, on, delta)`.
    fn set_rumble(&mut self, on: bool, delta: i32);
}

/// `GBASIOPlayerUpdate`.
pub fn update(host: &mut dyn Host) {
    if host.has_gb_player() {
        if host.check_screen() {
            let posted = host.inputs_posted().wrapping_add(1) % 3;
            host.set_inputs_posted(posted);
        } else {
            host.restore_key_callback();
        }
        host.set_tx_position(0);
        return;
    }
    if host.key_callback_present() {
        return;
    }
    if host.check_screen() {
        host.set_gb_player();
        host.set_inputs_posted(0);
        host.install_key_callback();
        if !host.driver_attached() {
            host.attach_player_driver();
        }
    }
}

/// `struct GBASIOPlayer` as a `struct GBASIODriver`.
pub struct Player {
    host: Box<dyn Host>,
    tx_position: u8,
}

impl Player {
    /// `GBASIOPlayerInit` for the driver half; the host supplies the machine.
    #[must_use]
    pub fn new(host: Box<dyn Host>) -> Self {
        Self {
            host,
            tx_position: 0,
        }
    }

    /// `gbp->txPosition`.
    #[must_use]
    pub const fn tx_position(&self) -> u8 {
        self.tx_position
    }

    /// Overwrites `gbp->txPosition` (the C field is public).
    ///
    /// The driver sequence position lives on the machine in C; here the host owns it so the
    /// per-frame [`update`] can reset it, with this field kept in step for the driver API.
    pub fn set_tx_position(&mut self, value: u8) {
        self.tx_position = value;
        self.host.set_tx_position(value);
    }

    /// The key read callback (`_gbpRead`), parameterised by `inputsPosted`.
    #[must_use]
    pub fn read_keys_for(&self) -> u16 {
        read_keys(self.host.inputs_posted())
    }

    /// `GBASIOPlayerUpdate` against this player's machine.
    pub fn update(&mut self) {
        update(&mut *self.host);
        self.tx_position = self.host.tx_position();
    }
}

impl SioDriver for Player {
    fn write_siocnt(&mut self, value: u16) -> Option<u16> {
        Some(value & 0x78FB)
    }

    fn handles_mode(&mut self, mode: SioMode) -> bool {
        mode == SioMode::Normal32
    }

    fn connected_devices(&mut self) -> i32 {
        1
    }

    fn start(&mut self) -> Option<bool> {
        let rx = u32::from(self.host.read_io(SioRegister::Siomulti0))
            | (u32::from(self.host.read_io(SioRegister::Siomulti1)) << 16);
        let tx_position = self.host.tx_position();
        self.tx_position = tx_position;
        if tx_position >= 12 {
            // 0x00 = Stop, 0x11 = Hard Stop, 0x22 = Start.
            let current_time = self.host.current_time();
            let delta = current_time.wrapping_sub(self.host.last_rumble());
            self.host.set_rumble((rx & 0x33) == 0x22, delta);
            self.host.set_last_rumble(current_time);
        }
        Some(true)
    }

    fn finish_normal32(&mut self) -> Option<u32> {
        let current = self.host.tx_position();
        let mut index = current;
        if current > 16 {
            index = 0;
        } else if current > 12 {
            index = 12;
        }
        let tx = TX_DATA[usize::from(index)];
        // C resets the stored position to zero past the last word and then increments it; in the
        // clamped 13..=16 range it increments the original position instead of the clamped one.
        let next = if current > 16 {
            1
        } else {
            current.wrapping_add(1)
        };
        self.host.set_tx_position(next);
        self.tx_position = next;
        Some(tx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_palette_and_tx_data_are_sized_like_c() {
        assert_eq!(LOGO_PALETTE.len(), 0x80);
        assert_eq!(TX_DATA.len(), 13);
        assert_eq!(read_keys(2), 0xF0);
        assert_eq!(read_keys(0), 0);
    }
}
