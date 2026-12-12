//! Rust port of `src/gba/sio/dolphin.c`.
//!
//! The Dolphin driver is the GBA side of the GameCube link protocol: a clock socket carries
//! 32-bit cycle slices from the console and a data socket carries Joybus command packets. The
//! driver schedules its own timing event, reads one command per event and answers through the
//! same data socket.
//!
//! Sockets are a host seam ([`Host`]): the port itself does no I/O, which also makes the
//! protocol testable without a real GameCube.

use gba_sio::{SioDriver, SioMode};

/// `BITS_PER_SECOND` (the C comment notes this is only kept for compatibility).
pub const BITS_PER_SECOND: i32 = 115_200;
/// `GBA_ARM7TDMI_FREQUENCY`.
pub const ARM7TDMI_FREQUENCY: i32 = 0x100_0000;
/// `CYCLES_PER_BIT`.
pub const CYCLES_PER_BIT: i32 = ARM7TDMI_FREQUENCY / BITS_PER_SECOND;
/// `CLOCK_GRAIN`.
pub const CLOCK_GRAIN: i32 = CYCLES_PER_BIT * 8;
/// `CLOCK_WAIT`, in milliseconds.
pub const CLOCK_WAIT: i32 = 500;

/// `DOLPHIN_CLOCK_PORT`.
pub const DOLPHIN_CLOCK_PORT: u16 = 49420;
/// `DOLPHIN_DATA_PORT`.
pub const DOLPHIN_DATA_PORT: u16 = 54970;

/// `VIDEO_TOTAL_LENGTH`, used by the clock-slice floor.
pub const VIDEO_TOTAL_LENGTH: i32 = 280_896;

const JOY_RESET: u8 = 0xFF;
const JOY_POLL: u8 = 0x00;
const JOY_RECV: u8 = 0x15;
const JOY_TRANS: u8 = 0x14;

/// `enum { WAIT_FOR_FIRST_CLOCK, WAIT_FOR_CLOCK, WAIT_FOR_COMMAND }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// `WAIT_FOR_FIRST_CLOCK`.
    WaitForFirstClock,
    /// `WAIT_FOR_CLOCK`.
    WaitForClock,
    /// `WAIT_FOR_COMMAND`.
    WaitForCommand,
}

/// The platform side of the driver: the two sockets and the scheduler.
///
/// `connect`, `recv_clock`, `recv_data` and `send_data` replace the `Socket` calls of the C
/// driver. `poll_*` is `SocketPoll` with `CLOCK_WAIT`. `joy_send` replaces
/// `GBASIOJOYSendCommand`, which lives in `sio.c`; a board forwards it to its serial unit.
pub trait Host {
    /// `GBASIODolphinConnect`: opens the data and clock connections.
    fn connect(&mut self, data_port: u16, clock_port: u16) -> bool;

    /// `!SOCKET_FAILED(dol->data)`.
    fn is_connected(&self) -> bool;

    /// `mTimingSchedule(&timing, &dol->event, delay)`.
    fn schedule_event(&mut self, delay: i32);

    /// `mTimingDeschedule(&timing, &dol->event)`.
    fn deschedule_event(&mut self);

    /// `SocketPoll(1, &clock, 0, 0, CLOCK_WAIT)`.
    fn poll_clock(&mut self);

    /// `SocketPoll(1, &data, 0, 0, CLOCK_WAIT)`.
    fn poll_data(&mut self);

    /// `SocketRecv(dol->clock, buffer, len)`.
    fn recv_clock(&mut self, buffer: &mut [u8]) -> usize;

    /// `SocketRecv(dol->data, buffer, len)`.
    fn recv_data(&mut self, buffer: &mut [u8]) -> usize;

    /// `SocketSend(dol->data, buffer, len)`.
    fn send_data(&mut self, buffer: &[u8]) -> usize;

    /// `GBASIOJOYSendCommand(&dol->d, command, data)`; returns the number of reply bytes
    /// written into `data`.
    fn joy_send(&mut self, command: u8, data: &mut [u8; 5]) -> usize;
}

/// `struct GBASIODolphin`.
pub struct Dolphin {
    host: Box<dyn Host>,
    clock_slice: i32,
    state: State,
    active: bool,
}

impl Dolphin {
    /// `GBASIODolphinCreate` plus socket ownership. The host starts disconnected unless
    /// [`Dolphin::connect`] is called.
    #[must_use]
    pub fn new(host: Box<dyn Host>) -> Self {
        let mut dolphin = Self {
            host,
            clock_slice: 0,
            state: State::WaitForFirstClock,
            active: false,
        };
        dolphin.host.deschedule_event();
        dolphin
    }

    /// `GBASIODolphinConnect`; ports left at zero select [`DOLPHIN_DATA_PORT`] and
    /// [`DOLPHIN_CLOCK_PORT`].
    pub fn connect(&mut self, data_port: u16, clock_port: u16) -> bool {
        let data_port = if data_port == 0 {
            DOLPHIN_DATA_PORT
        } else {
            data_port
        };
        let clock_port = if clock_port == 0 {
            DOLPHIN_CLOCK_PORT
        } else {
            clock_port
        };
        self.host.connect(data_port, clock_port)
    }

    /// `GBASIODolphinIsConnected`.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.host.is_connected()
    }

    /// The current state, exposed for boards and tests.
    #[must_use]
    pub const fn state(&self) -> State {
        self.state
    }

    /// Whether Joybus transfers are active (`dol->active`).
    #[must_use]
    pub const fn active(&self) -> bool {
        self.active
    }

    /// `dol->clockSlice`.
    #[must_use]
    pub const fn clock_slice(&self) -> i32 {
        self.clock_slice
    }

    fn flush(&mut self) {
        let mut buffer = [0u8; 32];
        while self.host.recv_clock(&mut buffer) == buffer.len() {}
        while self.host.recv_data(&mut buffer) == buffer.len() {}
    }

    /// `_flush` and the event deschedule of `GBASIODolphinReset`.
    pub fn reset(&mut self) {
        self.active = false;
        self.flush();
        self.host.deschedule_event();
        self.host.schedule_event(0);
    }

    /// `_processCommand`.
    fn process_command(&mut self, cycles_late: u32) -> i32 {
        // This does not include the stop bits due to compatibility reasons.
        let mut bits_on_line = 8i32;
        let mut buffer = [0u8; 6];
        let mut gotten = self.host.recv_data(&mut buffer[..1]);
        if gotten < 1 {
            return -1;
        }

        match buffer[0] {
            JOY_RESET | JOY_POLL => {
                bits_on_line += 24;
            }
            JOY_RECV => {
                gotten = self.host.recv_data(&mut buffer[1..5]);
                if gotten < 4 {
                    return -1;
                }
                // Fall through to JOY_TRANS.
                bits_on_line += 40;
            }
            JOY_TRANS => {
                bits_on_line += 40;
            }
            _ => {}
        }

        if !self.active {
            return 0;
        }

        let mut reply = [0u8; 5];
        reply.copy_from_slice(&buffer[1..6]);
        let sent = self.host.joy_send(buffer[0], &mut reply);
        self.host.send_data(&reply[..sent]);

        bits_on_line
            .wrapping_mul(CYCLES_PER_BIT)
            .wrapping_sub(cycles_late as i32)
    }

    /// `GBASIODolphinProcessEvents`, the driver-owned timing callback.
    pub fn run_event(&mut self, cycles_late: u32) {
        if !self.host.is_connected() {
            return;
        }

        self.clock_slice = self.clock_slice.wrapping_sub(cycles_late as i32);

        let mut next_event = CLOCK_GRAIN;
        if self.state == State::WaitForFirstClock {
            self.clock_slice = 0;
            self.state = State::WaitForClock;
        }
        if self.state == State::WaitForClock {
            if self.clock_slice < 0 {
                self.host.poll_clock();
            }
            let mut clock = [0u8; 4];
            if self.host.recv_clock(&mut clock) == 4 {
                let clock_slice = i32::from_be_bytes(clock);
                self.clock_slice = self.clock_slice.wrapping_add(clock_slice);
                self.state = State::WaitForCommand;
                next_event = 0;
            }
        }
        // `WAIT_FOR_CLOCK` falls through into `WAIT_FOR_COMMAND` in C, even when no clock slice
        // arrived.
        if self.state == State::WaitForCommand {
            if self.clock_slice < -VIDEO_TOTAL_LENGTH * 4 {
                self.host.poll_data();
            }
            if self.process_command(cycles_late) >= 0 {
                self.state = State::WaitForClock;
                next_event = CLOCK_GRAIN;
            }
        }

        self.clock_slice = self.clock_slice.wrapping_sub(next_event);
        self.host.schedule_event(next_event);
    }
}

impl SioDriver for Dolphin {
    fn init(&mut self) -> bool {
        self.clock_slice = 0;
        self.state = State::WaitForFirstClock;
        self.reset();
        true
    }

    fn reset(&mut self) {
        Dolphin::reset(self);
    }

    fn set_mode(&mut self, mode: SioMode) {
        self.active = mode == SioMode::JoyBus;
    }

    fn handles_mode(&mut self, mode: SioMode) -> bool {
        mode == SioMode::JoyBus
    }

    fn connected_devices(&mut self) -> i32 {
        1
    }

    fn run_event(&mut self, cycles_late: u32) {
        Dolphin::run_event(self, cycles_late);
    }
}
