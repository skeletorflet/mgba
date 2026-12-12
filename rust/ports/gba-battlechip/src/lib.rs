#![forbid(unsafe_code)]
//! Rust port of mGBA's BattleChip Gate device, from `src/gba/extra/battlechip.c`.
//!
//! The gate is a serial I/O peer for the Mega Man Battle Network games: it answers multiplayer
//! transfers with the fixed command handshake the games expect. [`BattlechipGate`] implements
//! [`SioDriver`] and reproduces the C device exactly: the sync/command/data handshake, the
//! reply tables for each gate flavor (BattleChip Gate, Progress Gate, Beast Link Gate and its US
//! variant), the chip ID reply, the resynchronisation commands and the `SIOCNT`/mode callbacks.
//!
//! # Attaching
//!
//! The device is a plain serial driver. Install it with [`attach`] on a serial unit, or hand
//! [`BattlechipGate::into_driver`] to a board's driver slot:
//!
//! ```
//! use gba_battlechip::{BattlechipGate, Flavor};
//!
//! let mut gate = BattlechipGate::create();
//! gate.set_flavor(Flavor::ProgressGate);
//! gate.set_chip_id(0x1234);
//! let driver = gate.into_driver();
//! ```
//!
//! The C driver reads `SIOMLT_SEND` directly out of the machine's I/O page when a multiplayer
//! transfer finishes. In this port the serial unit forwards every `SIOMLT_SEND` write to the
//! driver through [`SioDriver::write_siomlt_send`], so the same command is available without a
//! machine back-pointer. A standalone user can set it with
//! [`BattlechipGate::write_siomlt_send`].
//!
//! There is no save state in the C device, so the port has none either.

use gba_sio::{Sio, SioDriver, SioMode};

/// `BATTLECHIP_STATE_SYNC`: waiting for the `0x8FFF` start command.
pub const BATTLECHIP_STATE_SYNC: i32 = -1;
/// `BATTLECHIP_STATE_COMMAND`: the command handshake.
pub const BATTLECHIP_STATE_COMMAND: i32 = 0;
/// `BATTLECHIP_STATE_UNK_0`: first idle stage.
pub const BATTLECHIP_STATE_UNK_0: i32 = 1;
/// `BATTLECHIP_STATE_UNK_1`: second idle stage.
pub const BATTLECHIP_STATE_UNK_1: i32 = 2;
/// `BATTLECHIP_STATE_DATA_0`: first incrementing data word.
pub const BATTLECHIP_STATE_DATA_0: i32 = 3;
/// `BATTLECHIP_STATE_DATA_1`: second (decrementing) data word.
pub const BATTLECHIP_STATE_DATA_1: i32 = 4;
/// `BATTLECHIP_STATE_ID`: chip ID reply.
pub const BATTLECHIP_STATE_ID: i32 = 5;
/// `BATTLECHIP_STATE_UNK_2`: first zero reply.
pub const BATTLECHIP_STATE_UNK_2: i32 = 6;
/// `BATTLECHIP_STATE_UNK_3`: second zero reply.
pub const BATTLECHIP_STATE_UNK_3: i32 = 7;
/// `BATTLECHIP_STATE_END`: end of the handshake, then back to sync.
pub const BATTLECHIP_STATE_END: i32 = 8;

/// `BATTLECHIP_OK`: BattleChip Gate "device present" reply.
pub const BATTLECHIP_OK: u16 = 0xFFC6;
/// `PROGRESS_GATE_OK`: Progress Gate reply.
pub const PROGRESS_GATE_OK: u16 = 0xFFC7;
/// `BEAST_LINK_GATE_OK`: Beast Link Gate reply.
pub const BEAST_LINK_GATE_OK: u16 = 0xFFC4;
/// `BEAST_LINK_GATE_US_OK`: US Beast Link Gate reply.
pub const BEAST_LINK_GATE_US_OK: u16 = 0xFF00;
/// `BATTLECHIP_CONTINUE`: the idle reply word.
pub const BATTLECHIP_CONTINUE: u16 = 0xFFFF;

/// The gate flavors (`enum GBASIOBattleChipGateFlavor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Flavor {
    /// `GBA_FLAVOR_BATTLECHIP_GATE`.
    BattlechipGate = 4,
    /// `GBA_FLAVOR_PROGRESS_GATE`.
    ProgressGate = 5,
    /// `GBA_FLAVOR_BEAST_LINK_GATE`.
    BeastLinkGate = 6,
    /// `GBA_FLAVOR_BEAST_LINK_GATE_US`.
    BeastLinkGateUs = 7,
}

impl Flavor {
    /// The C enum value.
    #[must_use]
    pub const fn bits(self) -> i32 {
        self as i32
    }

    /// Parses the C enum value; unknown values use the C `default` arm (BattleChip Gate).
    #[must_use]
    pub const fn from_bits(bits: i32) -> Self {
        match bits {
            5 => Self::ProgressGate,
            6 => Self::BeastLinkGate,
            7 => Self::BeastLinkGateUs,
            _ => Self::BattlechipGate,
        }
    }

    /// The `ok` reply this flavor returns.
    #[must_use]
    pub const fn ok(self) -> u16 {
        match self {
            Self::BattlechipGate => BATTLECHIP_OK,
            Self::ProgressGate => PROGRESS_GATE_OK,
            Self::BeastLinkGate => BEAST_LINK_GATE_OK,
            Self::BeastLinkGateUs => BEAST_LINK_GATE_US_OK,
        }
    }
}

/// `struct GBASIOBattlechipGate`.
///
/// The two data words advance on every data stage, so the handshake changes as the game scans
/// the gate. [`create`](Self::create) mirrors the C `Create` memset (state 0, zero data);
/// [`init`](Self::init) installs the real starting values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BattlechipGate {
    chip_id: u16,
    flavor: Flavor,
    state: i32,
    data: [u16; 2],
    command: u16,
}

impl Default for BattlechipGate {
    fn default() -> Self {
        Self::create()
    }
}

impl BattlechipGate {
    /// `GBASIOBattlechipGateCreate`: chip ID 0, BattleChip Gate flavor, zeroed state.
    #[must_use]
    pub const fn create() -> Self {
        Self {
            chip_id: 0,
            flavor: Flavor::BattlechipGate,
            state: 0,
            data: [0; 2],
            command: 0,
        }
    }

    /// `GBASIOBattlechipGateInit`: start in sync with the handshake seeds.
    pub fn init(&mut self) {
        self.state = BATTLECHIP_STATE_SYNC;
        self.data[0] = 0x00FE;
        self.data[1] = 0xFFFE;
    }

    /// The chip ID returned during the [`BATTLECHIP_STATE_ID`] stage.
    #[must_use]
    pub const fn chip_id(&self) -> u16 {
        self.chip_id
    }

    /// Sets the chip ID.
    pub const fn set_chip_id(&mut self, chip_id: u16) {
        self.chip_id = chip_id;
    }

    /// The emulated gate flavor.
    #[must_use]
    pub const fn flavor(&self) -> Flavor {
        self.flavor
    }

    /// Sets the gate flavor.
    pub const fn set_flavor(&mut self, flavor: Flavor) {
        self.flavor = flavor;
    }

    /// The handshake state.
    #[must_use]
    pub const fn state(&self) -> i32 {
        self.state
    }

    /// Overwrites the handshake state.
    pub const fn set_state(&mut self, state: i32) {
        self.state = state;
    }

    /// The two handshake data words.
    #[must_use]
    pub const fn data(&self) -> [u16; 2] {
        self.data
    }

    /// Overwrites the handshake data words.
    pub const fn set_data(&mut self, data: [u16; 2]) {
        self.data = data;
    }

    /// The last `SIOMLT_SEND` word the driver was given.
    #[must_use]
    pub const fn command(&self) -> u16 {
        self.command
    }

    /// Supplies the command the game wrote to `SIOMLT_SEND`.
    ///
    /// The serial unit calls this through [`SioDriver::write_siomlt_send`] whenever the register
    /// is written. Values are already masked by the I/O write path (`0x7FFF`).
    pub const fn write_siomlt_send(&mut self, value: u16) {
        self.command = value;
    }

    /// `writeSIOCNT`: force the gate's clock/IRQ bits.
    #[must_use]
    pub const fn write_siocnt(&self, value: u16) -> u16 {
        (value & !0xC) | 0x8
    }

    /// `handlesMode`: the gate drives normal 32-bit and multiplayer transfers.
    #[must_use]
    pub const fn handles_mode(&self, mode: SioMode) -> bool {
        matches!(mode, SioMode::Normal32 | SioMode::Multi)
    }

    /// `connectedDevices`: one gate.
    #[must_use]
    pub const fn connected_devices(&self) -> i32 {
        1
    }

    /// `finishMultiplayer`: produce the reply for the current `SIOMLT_SEND` command and advance
    /// the handshake.
    ///
    /// The returned four words are `SIOMULTI0`-`SIOMULTI3`: the command echoed in slot 0, the
    /// gate's reply in slot 1, and `0xFFFF` in the other two.
    pub fn finish_multiplayer(&mut self) -> [u16; 4] {
        let cmd = self.command;
        let mut reply = 0xFFFF;

        if self.state != BATTLECHIP_STATE_COMMAND {
            // Resync if needed.
            match cmd {
                // EXE 5, 6
                0xA380 | 0xA390 | 0xA3A0 | 0xA3B0 | 0xA3C0 | 0xA3D0 => {
                    self.state = BATTLECHIP_STATE_SYNC;
                }
                // EXE 4
                0xA6C0 => {
                    self.state = BATTLECHIP_STATE_SYNC;
                }
                _ => {}
            }
        }

        match self.state {
            BATTLECHIP_STATE_SYNC => {
                if cmd != 0x8FFF {
                    self.state -= 1;
                }
                // Fall through.
                reply = self.flavor.ok();
            }
            BATTLECHIP_STATE_COMMAND => reply = self.flavor.ok(),
            BATTLECHIP_STATE_UNK_0 | BATTLECHIP_STATE_UNK_1 => reply = 0xFFFF,
            BATTLECHIP_STATE_DATA_0 => {
                reply = self.data[0];
                self.data[0] = self.data[0].wrapping_add(3) & 0x00FF;
            }
            BATTLECHIP_STATE_DATA_1 => {
                reply = self.data[1];
                self.data[1] = self.data[1].wrapping_sub(3) | 0xFC00;
            }
            BATTLECHIP_STATE_ID => reply = self.chip_id,
            BATTLECHIP_STATE_UNK_2 | BATTLECHIP_STATE_UNK_3 => reply = 0,
            BATTLECHIP_STATE_END => {
                reply = self.flavor.ok();
                self.state = BATTLECHIP_STATE_SYNC;
            }
            _ => {}
        }

        self.state += 1;

        [cmd, reply, 0xFFFF, 0xFFFF]
    }

    /// Turns the configured device into the boxed driver a serial unit or board installs.
    #[must_use]
    pub fn into_driver(self) -> Box<dyn SioDriver> {
        Box::new(self)
    }
}

impl SioDriver for BattlechipGate {
    fn init(&mut self) -> bool {
        BattlechipGate::init(self);
        true
    }

    fn handles_mode(&mut self, mode: SioMode) -> bool {
        BattlechipGate::handles_mode(self, mode)
    }

    fn connected_devices(&mut self) -> i32 {
        BattlechipGate::connected_devices(self)
    }

    fn write_siocnt(&mut self, value: u16) -> Option<u16> {
        Some(BattlechipGate::write_siocnt(self, value))
    }

    fn write_siomlt_send(&mut self, value: u16) {
        BattlechipGate::write_siomlt_send(self, value);
    }

    fn finish_multiplayer(&mut self) -> Option<[u16; 4]> {
        Some(BattlechipGate::finish_multiplayer(self))
    }
}

/// Installs a fresh BattleChip Gate in `sio` (`GBASIOSetDriver`).
///
/// The previous driver, if any, is deinitialized by [`Sio::set_driver`].
pub fn attach(sio: &mut Sio) {
    sio.set_driver(Some(BattlechipGate::create().into_driver()));
}

/// Installs an already configured gate in `sio`.
pub fn attach_gate(sio: &mut Sio, gate: BattlechipGate) {
    sio.set_driver(Some(gate.into_driver()));
}
