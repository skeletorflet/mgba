//! The GBA serial I/O unit, ported from `src/gba/sio.c`.
//!
//! [`Sio`] owns the state `struct GBASIO` keeps outside the complete event and the GBP player:
//! the mode, the attached driver, and the `RCNT`/`SIOCNT` words. Everything sio.c does to the
//! rest of the machine goes through [`SioHost`]:
//!
//! - I/O words are read and written one register at a time ([`SioRegister`]).
//! - The single transfer-complete event is scheduled and descheduled by the host; when it fires,
//!   the host calls [`Sio::finish`] with the cycles-late value.
//! - Interrupts are raised through the host.
//!
//! The C unit calls driver callbacks through `struct GBASIODriver`; that seam is
//! [`SioDriver`], owned by [`Sio`] exactly like the C pointer.

use crate::driver::SioDriver;
use crate::registers::{
    GBA_IRQ_SIO, MAX_GBAS, RCNT_INITIAL, SioMode, SioRegister, get, get_n, set, set_n,
};

/// `GBASIOCyclesPerTransfer[baud][connectedDevices]`.
const CYCLES_PER_TRANSFER: [[i32; MAX_GBAS]; 4] = [
    [31976, 63427, 94884, 125829],
    [8378, 16241, 24104, 31457],
    [5750, 10998, 16241, 20972],
    [3140, 5755, 8376, 10486],
];

/// `GBA_ARM7TDMI_FREQUENCY`.
const ARM7TDMI_FREQUENCY: i32 = 0x100_0000;

// `GBASIONormal` bit positions.
const NORMAL_SC: u32 = 0;
const NORMAL_INTERNAL_SC: u32 = 1;
const NORMAL_SI: u32 = 2;
const NORMAL_START: u32 = 7;
const NORMAL_IRQ: u32 = 14;

// `GBASIOMultiplayer` bit positions.
const MULTI_BAUD: u32 = 0;
const MULTI_SLAVE: u32 = 2;
const MULTI_READY: u32 = 3;
const MULTI_ID: u32 = 4;
const MULTI_BUSY: u32 = 7;
const MULTI_IRQ: u32 = 14;

// `GBASIORegisterRCNT` bit positions.
const RCNT_SC: u32 = 0;
const RCNT_SI: u32 = 2;

// Joybus register bits.
const JOYCNT_RESET: u16 = 0x0001;
const JOYCNT_RECV: u16 = 0x0002;
const JOYCNT_TRANS: u16 = 0x0004;
const JOYCNT_IRQ: u16 = 0x0040;
const JOYSTAT_RECV: u16 = 0x0002;
const JOYSTAT_TRANS: u16 = 0x0008;

/// Joybus command bytes (`enum GBASIOJOYCommand`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum JoyCommand {
    /// Reset the Joybus state (`JOY_RESET`).
    Reset = 0xFF,
    /// Poll for a device (`JOY_POLL`).
    Poll = 0x00,
    /// Receive a packet (`JOY_TRANS`).
    Trans = 0x14,
    /// Send a packet (`JOY_RECV`).
    Recv = 0x15,
}

impl JoyCommand {
    /// The command byte.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self as u8
    }

    /// Parses a command byte, mirroring the C switch that ignores unknown commands.
    #[must_use]
    pub const fn from_bits(bits: u8) -> Option<Self> {
        match bits {
            0xFF => Some(Self::Reset),
            0x00 => Some(Self::Poll),
            0x14 => Some(Self::Trans),
            0x15 => Some(Self::Recv),
            _ => None,
        }
    }
}

/// The machine the serial unit runs on.
///
/// This replaces the `struct GBA*` in `struct GBASIO`; the C fields the unit touches are the SIO
/// page of `memory.io`, the complete event in `struct mTiming`, and `GBARaiseIRQ`.
pub trait SioHost {
    /// Reads an I/O word (`memory.io[register.index()]`).
    fn read_register(&self, register: SioRegister) -> u16;

    /// Writes an I/O word with the value the serial unit computed (the raw `memory.io` store).
    fn write_register(&mut self, register: SioRegister, value: u16);

    /// Schedules the transfer-complete event `cycles` from now (`mTimingSchedule`).
    fn schedule_transfer(&mut self, cycles: i32);

    /// Deschedules the transfer-complete event (`mTimingDeschedule`).
    fn deschedule_transfer(&mut self);

    /// Raises `irq`, `cycles_late` cycles after the event that caused it (`GBARaiseIRQ`).
    fn raise_irq(&mut self, irq: u8, cycles_late: u32);
}

/// The `GBASIOTransferCycles` table lookup.
///
/// `connected` is the driver's device count; the C code rejects counts outside `0..MAX_GBAS` and
/// returns zero, which the host then schedules as an immediate event.
#[must_use]
pub fn transfer_cycles(mode: SioMode, siocnt: u16, connected: i32) -> i32 {
    if connected < 0 || connected >= MAX_GBAS as i32 {
        return 0;
    }
    match mode {
        SioMode::Multi => {
            CYCLES_PER_TRANSFER[get_n(siocnt, MULTI_BAUD, 2) as usize][connected as usize]
        }
        SioMode::Normal8 => {
            8 * ARM7TDMI_FREQUENCY
                / ((if get(siocnt, NORMAL_INTERNAL_SC) {
                    2048
                } else {
                    256
                }) * 1024)
        }
        SioMode::Normal32 => {
            32 * ARM7TDMI_FREQUENCY
                / ((if get(siocnt, NORMAL_INTERNAL_SC) {
                    2048
                } else {
                    256
                }) * 1024)
        }
        SioMode::Uart | SioMode::Gpio | SioMode::JoyBus => 0,
    }
}

/// The GBA serial I/O unit (`struct GBASIO` minus the complete event and GBP player).
pub struct Sio {
    mode: Option<SioMode>,
    driver: Option<Box<dyn SioDriver>>,
    rcnt: u16,
    siocnt: u16,
}

impl Default for Sio {
    fn default() -> Self {
        Self::new()
    }
}

impl Sio {
    /// `GBASIOInit`: no driver, then a reset. The complete event starts unscheduled; the host
    /// owns it.
    #[must_use]
    pub fn new() -> Self {
        let mut sio = Self {
            mode: None,
            driver: None,
            rcnt: 0,
            siocnt: 0,
        };
        sio.reset();
        sio
    }

    /// The current mode, or `None` before the reset inside [`Sio::new`] has run.
    #[must_use]
    pub const fn mode(&self) -> Option<SioMode> {
        self.mode
    }

    /// `RCNT`.
    #[must_use]
    pub const fn rcnt(&self) -> u16 {
        self.rcnt
    }

    /// Overwrites `RCNT`.
    ///
    /// C drivers receive `struct GBASIO*` and write `sio->rcnt` directly (the lockstep driver
    /// does this when it becomes ready). A Rust driver only sees its host, so the host applies
    /// the value with this setter. No mode switch is performed, exactly like a direct field
    /// store in C.
    pub fn set_rcnt(&mut self, value: u16) {
        self.rcnt = value;
    }

    /// Overwrites `SIOCNT` without running the write path.
    ///
    /// This is the counterpart of `sio->siocnt` stores in the C drivers.
    pub fn set_siocnt(&mut self, value: u16) {
        self.siocnt = value;
    }

    /// `SIOCNT`.
    #[must_use]
    pub const fn siocnt(&self) -> u16 {
        self.siocnt
    }

    /// Whether a driver is attached (`sio->driver != NULL`).
    #[must_use]
    pub const fn driver_attached(&self) -> bool {
        self.driver.is_some()
    }

    /// The next deadline of the driver-owned event, if any. The host uses this when scheduling
    /// its own event queue; `sio.c` itself only owns the complete event.
    #[must_use]
    pub fn next_driver_event(&self) -> Option<i32> {
        self.driver.as_ref().and_then(|driver| driver.next_event())
    }

    /// Runs the driver-owned event. The host calls this when its schedule says the deadline
    /// from [`Self::next_driver_event`] has passed.
    pub fn run_driver_event(&mut self, cycles_late: u32) {
        if let Some(driver) = &mut self.driver {
            driver.run_event(cycles_late);
        }
    }

    /// `GBASIODeinit`: deinitializes the driver without detaching it.
    pub fn deinit(&mut self) {
        if let Some(driver) = &mut self.driver {
            driver.deinit();
        }
    }

    /// `GBASIOReset`: driver reset, `RCNT = RCNT_INITIAL`, `SIOCNT = 0`, then a mode switch.
    ///
    /// The C reset neither deschedules a pending complete event nor touches `memory.io`; the
    /// caller is responsible for the same ordering.
    pub fn reset(&mut self) {
        if let Some(driver) = &mut self.driver {
            driver.reset();
        }
        self.rcnt = RCNT_INITIAL;
        self.siocnt = 0;
        self.mode = None;
        self.switch_mode();
    }

    /// `GBASIOSetDriver`: deinitializes the old driver, installs `driver`, and runs its `init`
    /// hook. A failed init is deinitialized but stays attached, like the C error path.
    pub fn set_driver(&mut self, driver: Option<Box<dyn SioDriver>>) {
        if let Some(old) = &mut self.driver {
            old.deinit();
        }
        self.driver = driver;
        if let Some(driver) = &mut self.driver
            && !driver.init()
        {
            driver.deinit();
        }
    }

    /// `_switchMode`: derives the mode from `RCNT`/`SIOCNT`, notifies the driver, and mirrors the
    /// device ID into `RCNT`'s SI bit in multiplayer mode.
    fn switch_mode(&mut self) {
        let bits = ((self.rcnt & 0xC000) | (self.siocnt & 0x3000)) >> 12;
        let new_mode = SioMode::from_bits(bits);
        if self.mode == Some(new_mode) {
            return;
        }
        self.mode = Some(new_mode);
        if let Some(driver) = &mut self.driver {
            driver.set_mode(new_mode);
        }
        if new_mode == SioMode::Multi {
            let id = self
                .driver
                .as_mut()
                .and_then(|driver| driver.device_id())
                .unwrap_or(0);
            self.rcnt = set(self.rcnt, RCNT_SI, id != 0);
        }
    }

    /// `GBASIOWriteRCNT`.
    ///
    /// `GBAIOWrite` masks the value with `0xC1FF` before calling. The high two bits always come
    /// from the written value; the low bits come from the driver (GPIO keeps bits 0-8, every
    /// other mode keeps bits 4-8) or from the written value.
    pub fn write_rcnt(&mut self, value: u16) {
        self.rcnt &= 0x1FF;
        self.rcnt |= value & 0xC000;
        self.switch_mode();
        if let Some(written) = self
            .driver
            .as_mut()
            .and_then(|driver| driver.write_rcnt(value))
        {
            if self.mode == Some(SioMode::Gpio) {
                self.rcnt = (written & 0x1FF) | (self.rcnt & 0xC000);
            } else {
                self.rcnt = (written & 0x1F0) | (self.rcnt & 0xC00F);
            }
        } else if self.mode == Some(SioMode::Gpio) {
            self.rcnt &= 0xC000;
            self.rcnt |= value & 0x1FF;
        } else {
            self.rcnt &= 0xC00F;
            self.rcnt |= value & 0x1F0;
        }
    }

    /// `_startTransfer`: asks the driver whether it owns the transfer, then schedules the
    /// complete event.
    fn start_transfer(&mut self, host: &mut impl SioHost) {
        if let Some(driver) = &mut self.driver
            && let Some(started) = driver.start()
            && !started
        {
            // Transfer completion is handled internally to the driver.
            return;
        }
        let connected = self
            .driver
            .as_mut()
            .map_or(0, |driver| driver.connected_devices());
        host.deschedule_transfer();
        let cycles = transfer_cycles(
            self.mode.expect("mode is set after reset"),
            self.siocnt,
            connected,
        );
        host.schedule_transfer(cycles);
    }

    /// `GBASIOWriteSIOCNT`.
    ///
    /// `GBAIOWrite` masks the value with `0x7FFF` before calling. Note that a mode change only
    /// stores the two mode bits into `SIOCNT` before the mode switch; the rest of the write is
    /// merged afterwards, and `_startTransfer` sees that intermediate (or the previous,
    /// unchanged) value. Baud/clock selection therefore reads the pre-write `SIOCNT`, exactly as
    /// in C.
    pub fn write_siocnt(&mut self, host: &mut impl SioHost, value: u16) {
        let mut value = value;
        if (value ^ self.siocnt) & 0x3000 != 0 {
            self.siocnt = value & 0x3000;
            self.switch_mode();
        }
        let mode = self.mode.expect("mode is set after reset");

        let mut id = 0;
        let mut connected = 0;
        let mut handles = false;
        if let Some(driver) = &mut self.driver {
            handles = driver.handles_mode(mode);
            if handles {
                id = driver.device_id().unwrap_or(0);
                connected = driver.connected_devices();
            }
        }

        match mode {
            SioMode::Multi => {
                value &= 0xFF83;
                value = set(value, MULTI_SLAVE, id != 0 || connected == 0);
                value = set_n(value, MULTI_ID, 2, id as u16);
                value |= self.siocnt & 0x00FC;

                // SC appears to float in multi mode when not doing a transfer, high while idle
                // and low while active. The C unit always fills it here.
                self.rcnt = set(self.rcnt, RCNT_SC, true);

                if get(value, MULTI_BUSY) && !get(self.siocnt, MULTI_BUSY) && id == 0 {
                    host.write_register(SioRegister::Siomulti0, 0xFFFF);
                    host.write_register(SioRegister::Siomulti1, 0xFFFF);
                    host.write_register(SioRegister::Siomulti2, 0xFFFF);
                    host.write_register(SioRegister::Siomulti3, 0xFFFF);
                    self.rcnt = set(self.rcnt, RCNT_SC, false);
                    self.start_transfer(host);
                }
            }
            SioMode::Normal8 | SioMode::Normal32 => {
                // This line is pulled up by the clock owner while the clock is idle. If there is
                // no clock owner it is just hi-Z.
                if get(value, NORMAL_SC) {
                    self.rcnt = set(self.rcnt, RCNT_SC, true);
                }
                if get(value, NORMAL_START) && !get(self.siocnt, NORMAL_START) {
                    self.start_transfer(host);
                }
            }
            SioMode::Uart | SioMode::Gpio | SioMode::JoyBus => {}
        }

        let written = if handles {
            self.driver
                .as_mut()
                .and_then(|driver| driver.write_siocnt(value))
        } else {
            None
        };
        self.siocnt = match written {
            Some(value) => value,
            // Dummy drivers: fill the bits they would otherwise drive.
            None => match mode {
                SioMode::Normal8 | SioMode::Normal32 => set(value, NORMAL_SI, true),
                SioMode::Multi => set(value, MULTI_READY, true),
                SioMode::Uart | SioMode::Gpio | SioMode::JoyBus => value,
            },
        };
    }

    /// `GBASIOWriteRegister`: returns the value the caller stores into `memory.io`.
    ///
    /// The caller is `GBAIOWrite`'s SIO arm, which routes only
    /// `SIODATA32_LO`/`HI`, `SIOMLT_SEND`/`SIODATA8`, `JOYCNT`, `JOYSTAT`,
    /// `JOY_TRANS_LO`/`HI` and `JOY_RECV_LO`/`HI` here, and which sets `JOYSTAT`'s transfer bit
    /// before a `JOY_TRANS_LO`/`HI` write. Unhandled registers read back the stored word, exactly
    /// like the C fallback.
    pub fn write_register(
        &mut self,
        host: &impl SioHost,
        register: SioRegister,
        value: u16,
    ) -> u16 {
        // The C code only uses the ID for its debug log, but the driver callback still runs.
        if let Some(driver) = &mut self.driver {
            let _ = driver.device_id();
            if register == SioRegister::SiomltSend {
                driver.write_siomlt_send(value);
            }
        }

        let mode = self.mode.expect("mode is set after reset");
        let mut value = value;
        let handled = match mode {
            SioMode::JoyBus => match register {
                SioRegister::SiomltSend | SioRegister::JoyTransLo | SioRegister::JoyTransHi => true,
                SioRegister::Joycnt => {
                    value = joycnt_write(host.read_register(register), value);
                    true
                }
                SioRegister::Joystat => {
                    value = (value & 0x0030) | (host.read_register(register) & !0x30);
                    true
                }
                SioRegister::Siomulti0
                | SioRegister::Siomulti1
                | SioRegister::Siomulti2
                | SioRegister::Siomulti3
                | SioRegister::JoyRecvLo
                | SioRegister::JoyRecvHi => false,
            },
            SioMode::Normal8 => match register {
                SioRegister::SiomltSend => true,
                SioRegister::Joycnt => {
                    value = joycnt_write(host.read_register(register), value);
                    true
                }
                _ => false,
            },
            SioMode::Normal32 => match register {
                SioRegister::Siomulti0 | SioRegister::Siomulti1 | SioRegister::SiomltSend => true,
                SioRegister::Joycnt => {
                    value = joycnt_write(host.read_register(register), value);
                    true
                }
                _ => false,
            },
            SioMode::Multi | SioMode::Uart => match register {
                SioRegister::SiomltSend => true,
                SioRegister::Joycnt => {
                    value = joycnt_write(host.read_register(register), value);
                    true
                }
                _ => false,
            },
            SioMode::Gpio => false,
        };
        if handled {
            value
        } else {
            host.read_register(register)
        }
    }

    /// The complete event callback (`_sioFinish`): lets the driver supply the received data,
    /// then writes it and raises the serial interrupt when enabled.
    pub fn finish(&mut self, host: &mut impl SioHost, cycles_late: u32) {
        match self.mode.expect("mode is set after reset") {
            SioMode::Multi => {
                let data = self
                    .driver
                    .as_mut()
                    .and_then(|driver| driver.finish_multiplayer())
                    .unwrap_or([0; 4]);
                self.multiplayer_finish_transfer(host, data, cycles_late);
            }
            SioMode::Normal8 => {
                let data = self
                    .driver
                    .as_mut()
                    .and_then(|driver| driver.finish_normal8())
                    .unwrap_or(0);
                self.normal8_finish_transfer(host, data, cycles_late);
            }
            SioMode::Normal32 => {
                let data = self
                    .driver
                    .as_mut()
                    .and_then(|driver| driver.finish_normal32())
                    .unwrap_or(0);
                self.normal32_finish_transfer(host, data, cycles_late);
            }
            SioMode::Uart | SioMode::Gpio | SioMode::JoyBus => {}
        }
    }

    /// `GBASIOMultiplayerFinishTransfer`.
    pub fn multiplayer_finish_transfer(
        &mut self,
        host: &mut impl SioHost,
        data: [u16; 4],
        cycles_late: u32,
    ) {
        let id = self
            .driver
            .as_mut()
            .and_then(|driver| driver.device_id())
            .unwrap_or(0);
        host.write_register(SioRegister::Siomulti0, data[0]);
        host.write_register(SioRegister::Siomulti1, data[1]);
        host.write_register(SioRegister::Siomulti2, data[2]);
        host.write_register(SioRegister::Siomulti3, data[3]);

        self.siocnt = set(self.siocnt, MULTI_BUSY, false);
        self.siocnt = set_n(self.siocnt, MULTI_ID, 2, id as u16);

        self.rcnt = set(self.rcnt, RCNT_SC, true);

        if get(self.siocnt, MULTI_IRQ) {
            host.raise_irq(GBA_IRQ_SIO, cycles_late);
        }
    }

    /// `GBASIONormal8FinishTransfer`.
    pub fn normal8_finish_transfer(&mut self, host: &mut impl SioHost, data: u8, cycles_late: u32) {
        self.siocnt = set(self.siocnt, NORMAL_START, false);
        host.write_register(SioRegister::SiomltSend, u16::from(data));
        if get(self.siocnt, NORMAL_IRQ) {
            host.raise_irq(GBA_IRQ_SIO, cycles_late);
        }
    }

    /// `GBASIONormal32FinishTransfer`.
    pub fn normal32_finish_transfer(
        &mut self,
        host: &mut impl SioHost,
        data: u32,
        cycles_late: u32,
    ) {
        self.siocnt = set(self.siocnt, NORMAL_START, false);
        host.write_register(SioRegister::Siomulti0, data as u16);
        host.write_register(SioRegister::Siomulti1, (data >> 16) as u16);
        if get(self.siocnt, NORMAL_IRQ) {
            host.raise_irq(GBA_IRQ_SIO, cycles_late);
        }
    }

    /// `GBASIOJOYSendCommand`.
    ///
    /// `data` is the command payload buffer; it must hold three bytes for reset/poll, four for
    /// receive and five for transfer, like the C callers allocate. Returns the number of bytes
    /// the driver should use.
    pub fn joy_send_command(
        &mut self,
        host: &mut impl SioHost,
        command: JoyCommand,
        data: &mut [u8],
    ) -> usize {
        match command {
            JoyCommand::Reset => {
                host.write_register(
                    SioRegister::Joycnt,
                    host.read_register(SioRegister::Joycnt) | JOYCNT_RESET,
                );
                if host.read_register(SioRegister::Joycnt) & JOYCNT_IRQ != 0 {
                    host.raise_irq(GBA_IRQ_SIO, 0);
                }
                joy_poll(host, data);
                3
            }
            JoyCommand::Poll => {
                joy_poll(host, data);
                3
            }
            JoyCommand::Recv => {
                host.write_register(
                    SioRegister::Joycnt,
                    host.read_register(SioRegister::Joycnt) | JOYCNT_RECV,
                );
                host.write_register(
                    SioRegister::Joystat,
                    host.read_register(SioRegister::Joystat) | JOYSTAT_RECV,
                );
                host.write_register(
                    SioRegister::JoyRecvLo,
                    u16::from(data[0]) | (u16::from(data[1]) << 8),
                );
                host.write_register(
                    SioRegister::JoyRecvHi,
                    u16::from(data[2]) | (u16::from(data[3]) << 8),
                );
                data[0] = host.read_register(SioRegister::Joystat) as u8;

                if host.read_register(SioRegister::Joycnt) & JOYCNT_IRQ != 0 {
                    host.raise_irq(GBA_IRQ_SIO, 0);
                }
                1
            }
            JoyCommand::Trans => {
                data[0] = host.read_register(SioRegister::JoyTransLo) as u8;
                data[1] = (host.read_register(SioRegister::JoyTransLo) >> 8) as u8;
                data[2] = host.read_register(SioRegister::JoyTransHi) as u8;
                data[3] = (host.read_register(SioRegister::JoyTransHi) >> 8) as u8;
                data[4] = host.read_register(SioRegister::Joystat) as u8;

                host.write_register(
                    SioRegister::Joycnt,
                    host.read_register(SioRegister::Joycnt) | JOYCNT_TRANS,
                );
                host.write_register(
                    SioRegister::Joystat,
                    host.read_register(SioRegister::Joystat) & !JOYSTAT_TRANS,
                );

                if host.read_register(SioRegister::Joycnt) & JOYCNT_IRQ != 0 {
                    host.raise_irq(GBA_IRQ_SIO, 0);
                }
                5
            }
        }
    }
}

/// `GBASIONormalFillSi` / the Joybus poll reply.
fn joy_poll(host: &mut impl SioHost, data: &mut [u8]) {
    data[0] = 0x00;
    data[1] = 0x04;
    data[2] = host.read_register(SioRegister::Joystat) as u8;
}

/// The write-1-to-clear `JOYCNT` merge: bit 6 comes from the new value, bits 0-2 are cleared when
/// written as one, and everything else keeps the stored word.
fn joycnt_write(old: u16, value: u16) -> u16 {
    (value & JOYCNT_IRQ) | (old & !(value & 0x0007) & !JOYCNT_IRQ)
}
