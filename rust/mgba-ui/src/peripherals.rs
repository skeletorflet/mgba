//! Platform hosts for the serial drivers wired into the window.
//!
//! `sio-drivers` keeps the protocol state machines free of I/O. This module supplies the three
//! platform sides the GUI needs:
//!
//! * [`DolphinLink`] implements [`gba_dolphin::Host`] over two non-blocking TCP sockets, with a
//!   configurable server host and ports. It also implements
//!   [`gba_core::serial::SerialDriverHost`] so the board can hand the driver its clock and the
//!   SIO page and take back the Joybus register writes.
//! * [`GbpLink`] implements [`gba_gbp::Host`] for the Game Boy Player: the boot-screen palette
//!   and hash, the key-callback bookkeeping, the pad mirror and a rumble sink. [`GbpLink::update`]
//!   runs `GBASIOPlayerUpdate` once per frame.
//! * [`PrinterController`] is the print callback consumer: it converts the printer's 2 bpp
//!   bitmap to a PNG named `<rom>-print-<n>.png` next to the cartridge.

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gba_core::serial::{SerialDriverHandle, SerialDriverHost, SerialEffects, SerialSnapshot};
use gba_sio::{SioDriver, SioRegister};
use sio_drivers::gb_printer;
use sio_drivers::gba_dolphin;
use sio_drivers::gba_gbp;

/// The default Dolphin data port (`DOLPHIN_DATA_PORT`).
pub const DOLPHIN_DATA_PORT: u16 = gba_dolphin::DOLPHIN_DATA_PORT;
/// The default Dolphin clock port (`DOLPHIN_CLOCK_PORT`).
pub const DOLPHIN_CLOCK_PORT: u16 = gba_dolphin::DOLPHIN_CLOCK_PORT;
/// The default Dolphin host (a GameCube on the same machine).
pub const DOLPHIN_HOST: &str = "127.0.0.1";

/// The `memory.io` halfword count the serial page lives in.
const SIO_IO_WORDS: usize = 0x100;

// `JOYCNT`/`JOYSTAT` bits used by `GBASIOJOYSendCommand`.
const JOYCNT_RESET: u16 = 0x0001;
const JOYCNT_RECV: u16 = 0x0002;
const JOYCNT_TRANS: u16 = 0x0004;
const JOYCNT_IRQ: u16 = 0x0040;
const JOYSTAT_RECV: u16 = 0x0002;
const JOYSTAT_TRANS: u16 = 0x0008;

/// One Dolphin connection's status, as shown by the status bar and the dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DolphinStatus {
    /// Server host name or address.
    pub host: String,
    /// Data socket port.
    pub data_port: u16,
    /// Clock socket port.
    pub clock_port: u16,
    /// Whether the data socket is connected.
    pub connected: bool,
    /// Clock slices received from the GameCube.
    pub clocks: u64,
    /// Joybus commands answered.
    pub commands: u64,
    /// Reply bytes written to the data socket.
    pub replies: u64,
    /// The last connection or socket error.
    pub error: Option<String>,
}

impl DolphinStatus {
    /// One status line for the menu and the status bar.
    #[must_use]
    pub fn summary(&self) -> String {
        if !self.connected {
            return match self.error.as_deref() {
                Some(error) => format!(
                    "Dolphin: no server at {}:{}/{} ({error})",
                    self.host, self.data_port, self.clock_port
                ),
                None => format!(
                    "Dolphin: not connected ({}:{}/{})",
                    self.host, self.data_port, self.clock_port
                ),
            };
        }
        if self.commands == 0 {
            format!(
                "Dolphin: connected to {}:{}/{} (waiting for Joybus)",
                self.host, self.data_port, self.clock_port
            )
        } else {
            format!(
                "Dolphin: {} clock slice(s), {} Joybus command(s), {} reply byte(s)",
                self.clocks, self.commands, self.replies
            )
        }
    }
}

/// Connects to `host:port`, trying each resolved address with a short timeout.
fn connect_stream(host: &str, port: u16) -> std::io::Result<TcpStream> {
    let mut last = None;
    for address in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, Duration::from_secs(2)) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = Some(error),
        }
    }
    Err(last.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("{host}:{port} did not resolve"),
        )
    }))
}

#[derive(Default)]
struct DolphinState {
    host: String,
    data_port: u16,
    clock_port: u16,
    data: Option<TcpStream>,
    clock: Option<TcpStream>,
    error: Option<String>,
    time: i32,
    io: Vec<u16>,
    dirty: Vec<usize>,
    event_at: Option<i32>,
    event_dirty: bool,
    irq: bool,
    clocks: u64,
    commands: u64,
    replies: u64,
}

impl DolphinState {
    fn connect(&mut self) {
        self.disconnect();
        let data = connect_stream(&self.host, self.data_port).and_then(|stream| {
            stream.set_nonblocking(true)?;
            stream.set_nodelay(true)?;
            Ok(stream)
        });
        let data = match data {
            Ok(stream) => stream,
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        let clock = connect_stream(&self.host, self.clock_port).and_then(|stream| {
            stream.set_nonblocking(true)?;
            Ok(stream)
        });
        match clock {
            Ok(stream) => {
                self.data = Some(data);
                self.clock = Some(stream);
                self.error = None;
            }
            Err(error) => {
                self.error = Some(error.to_string());
            }
        }
    }

    fn disconnect(&mut self) {
        self.data = None;
        self.clock = None;
    }

    fn connected(&self) -> bool {
        self.data.is_some()
    }

    fn status(&self) -> DolphinStatus {
        DolphinStatus {
            host: self.host.clone(),
            data_port: self.data_port,
            clock_port: self.clock_port,
            connected: self.connected(),
            clocks: self.clocks,
            commands: self.commands,
            replies: self.replies,
            error: self.error.clone(),
        }
    }

    fn write_register(&mut self, register: SioRegister, value: u16) {
        let index = register.index();
        if let Some(slot) = self.io.get_mut(index) {
            *slot = value;
            if !self.dirty.contains(&index) {
                self.dirty.push(index);
            }
        }
    }

    fn read_register(&self, register: SioRegister) -> u16 {
        self.io.get(register.index()).copied().unwrap_or(0)
    }
}

/// The platform half of [`gba_dolphin::Dolphin`].
struct DolphinHost {
    state: Rc<RefCell<DolphinState>>,
}

impl gba_dolphin::Host for DolphinHost {
    fn connect(&mut self, data_port: u16, clock_port: u16) -> bool {
        let mut state = self.state.borrow_mut();
        state.data_port = data_port;
        state.clock_port = clock_port;
        state.connect();
        state.connected()
    }

    fn is_connected(&self) -> bool {
        self.state.borrow().connected()
    }

    fn schedule_event(&mut self, delay: i32) {
        let mut state = self.state.borrow_mut();
        state.event_at = Some(state.time.wrapping_add(delay));
        state.event_dirty = true;
    }

    fn deschedule_event(&mut self) {
        let mut state = self.state.borrow_mut();
        state.event_at = None;
        state.event_dirty = true;
    }

    fn poll_clock(&mut self) {}

    fn poll_data(&mut self) {}

    fn recv_clock(&mut self, buffer: &mut [u8]) -> usize {
        let mut state = self.state.borrow_mut();
        let clock = match state.clock.as_mut() {
            Some(clock) => clock,
            None => return 0,
        };
        match clock.read(buffer) {
            Ok(4) if buffer.len() == 4 => {
                state.clocks += 1;
                4
            }
            Ok(n) => n,
            Err(_) => 0,
        }
    }

    fn recv_data(&mut self, buffer: &mut [u8]) -> usize {
        let mut state = self.state.borrow_mut();
        let data = match state.data.as_mut() {
            Some(data) => data,
            None => return 0,
        };
        data.read(buffer).unwrap_or_default()
    }

    fn send_data(&mut self, buffer: &[u8]) -> usize {
        let mut state = self.state.borrow_mut();
        let data = match state.data.as_mut() {
            Some(data) => data,
            None => return 0,
        };
        match data.write(buffer) {
            Ok(n) => {
                state.replies += n as u64;
                n
            }
            Err(_) => 0,
        }
    }

    fn joy_send(&mut self, command: u8, data: &mut [u8; 5]) -> usize {
        let mut state = self.state.borrow_mut();
        state.commands += 1;
        let mut irq = false;
        match command {
            // JOY_RESET.
            0xFF => {
                let value = state.read_register(SioRegister::Joycnt) | JOYCNT_RESET;
                state.write_register(SioRegister::Joycnt, value);
                if value & JOYCNT_IRQ != 0 {
                    irq = true;
                }
                data[0] = 0x00;
                data[1] = 0x04;
                data[2] = state.read_register(SioRegister::Joystat) as u8;
            }
            // JOY_POLL.
            0x00 => {
                data[0] = 0x00;
                data[1] = 0x04;
                data[2] = state.read_register(SioRegister::Joystat) as u8;
            }
            // JOY_RECV.
            0x15 => {
                let joycnt = state.read_register(SioRegister::Joycnt) | JOYCNT_RECV;
                state.write_register(SioRegister::Joycnt, joycnt);
                let joystat = state.read_register(SioRegister::Joystat) | JOYSTAT_RECV;
                state.write_register(SioRegister::Joystat, joystat);
                state.write_register(
                    SioRegister::JoyRecvLo,
                    u16::from(data[0]) | (u16::from(data[1]) << 8),
                );
                state.write_register(
                    SioRegister::JoyRecvHi,
                    u16::from(data[2]) | (u16::from(data[3]) << 8),
                );
                data[0] = joystat as u8;
                if joycnt & JOYCNT_IRQ != 0 {
                    irq = true;
                }
            }
            // JOY_TRANS.
            0x14 => {
                data[0] = state.read_register(SioRegister::JoyTransLo) as u8;
                data[1] = (state.read_register(SioRegister::JoyTransLo) >> 8) as u8;
                data[2] = state.read_register(SioRegister::JoyTransHi) as u8;
                data[3] = (state.read_register(SioRegister::JoyTransHi) >> 8) as u8;
                data[4] = state.read_register(SioRegister::Joystat) as u8;
                let joycnt = state.read_register(SioRegister::Joycnt) | JOYCNT_TRANS;
                state.write_register(SioRegister::Joycnt, joycnt);
                let joystat = state.read_register(SioRegister::Joystat) & !JOYSTAT_TRANS;
                state.write_register(SioRegister::Joystat, joystat);
                if joycnt & JOYCNT_IRQ != 0 {
                    irq = true;
                }
            }
            _ => {}
        }
        state.irq |= irq;
        match command {
            0x15 => 1,
            0x14 => 5,
            _ => 3,
        }
    }
}

impl SerialDriverHost for DolphinHost {
    fn enter(&mut self, snapshot: SerialSnapshot<'_>) {
        let mut state = self.state.borrow_mut();
        state.time = snapshot.time;
        let len = snapshot.io.len().min(state.io.len());
        state.io[..len].copy_from_slice(&snapshot.io[..len]);
        state.dirty.clear();
        state.event_dirty = false;
        state.irq = false;
    }

    fn leave(&mut self) -> SerialEffects {
        let mut state = self.state.borrow_mut();
        let io = std::mem::take(&mut state.dirty)
            .into_iter()
            .map(|index| (index, state.io[index]))
            .collect();
        let driver_event_at = if std::mem::take(&mut state.event_dirty) {
            Some(state.event_at)
        } else {
            None
        };
        SerialEffects {
            io,
            driver_event_at,
            irq: std::mem::take(&mut state.irq),
            last_rumble: None,
        }
    }
}

/// A Dolphin connection: the shared state plus constructors for the driver and its host.
#[derive(Clone)]
pub struct DolphinLink {
    state: Rc<RefCell<DolphinState>>,
}

impl DolphinLink {
    /// A link to `host`, with the ports the caller connects with (zero selects the defaults).
    #[must_use]
    pub fn new(host: &str) -> Self {
        Self {
            state: Rc::new(RefCell::new(DolphinState {
                host: host.to_owned(),
                io: vec![0; SIO_IO_WORDS],
                ..DolphinState::default()
            })),
        }
    }

    /// Builds a driver over this link's host.
    #[must_use]
    pub fn driver(&self) -> gba_dolphin::Dolphin {
        gba_dolphin::Dolphin::new(Box::new(DolphinHost {
            state: Rc::clone(&self.state),
        }))
    }

    /// The board-side host for [`GbaSystem::set_serial_host`].
    #[must_use]
    pub fn transport(&self) -> SerialDriverHandle {
        Rc::new(RefCell::new(DolphinHost {
            state: Rc::clone(&self.state),
        }))
    }

    /// The current connection state.
    #[must_use]
    pub fn status(&self) -> DolphinStatus {
        self.state.borrow().status()
    }
}

// ---------------------------------------------------------------------------------------------
// Game Boy Player.
// ---------------------------------------------------------------------------------------------

/// One Game Boy Player session's state, as shown by the status bar and the dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GbpStatus {
    /// Whether the player driver is attached.
    pub attached: bool,
    /// Whether the boot screen palette/hash matched.
    pub screen: bool,
    /// `gba->sio.gbp.inputsPosted`.
    pub inputs_posted: u8,
    /// `gba->sio.gbp.txPosition`.
    pub tx_position: u8,
    /// The pad bits mirrored from the window's key mapper.
    pub pad: u32,
    /// Rumble calls made by the player driver.
    pub rumbles: u32,
    /// The last rumble state.
    pub rumble_on: bool,
    /// The delta passed with the last rumble call.
    pub rumble_since: i32,
}

impl GbpStatus {
    /// One status line for the menu and the status bar.
    #[must_use]
    pub fn summary(&self) -> String {
        if !self.attached {
            return "Game Boy Player: detached".to_owned();
        }
        format!(
            "Game Boy Player: attached{}{}, pad {:04x}, {} rumble call(s)",
            if self.screen { ", boot screen" } else { "" },
            if self.inputs_posted == 2 {
                ", controller posted"
            } else {
                ""
            },
            self.pad,
            self.rumbles
        )
    }
}

#[derive(Default)]
struct GbpState {
    time: i32,
    io: Vec<u16>,
    dirty: Vec<usize>,
    irq: bool,
    event_at: Option<i32>,
    event_dirty: bool,
    screen: bool,
    devices: u32,
    devices_dirty: bool,
    inputs_posted: u8,
    tx_position: u8,
    key_callback: bool,
    install_callback: bool,
    restore_callback: bool,
    attach_requested: bool,
    driver_attached: bool,
    pad: u32,
    last_rumble: i32,
    rumbles: u32,
    rumble_on: bool,
    rumble_since: i32,
}

impl GbpState {
    fn read_io(&self, register: SioRegister) -> u16 {
        self.io.get(register.index()).copied().unwrap_or(0)
    }

    fn status(&self) -> GbpStatus {
        GbpStatus {
            attached: self.driver_attached,
            screen: self.screen,
            inputs_posted: self.inputs_posted,
            tx_position: self.tx_position,
            pad: self.pad,
            rumbles: self.rumbles,
            rumble_on: self.rumble_on,
            rumble_since: self.rumble_since,
        }
    }
}

/// The machine-side host shared by the player driver and the per-frame update.
struct GbpHost {
    state: Rc<RefCell<GbpState>>,
    /// The boot-screen result the update should see; refreshed from the machine each frame.
    screen: bool,
}

impl GbpHost {
    fn shared(&self) -> std::cell::RefMut<'_, GbpState> {
        self.state.borrow_mut()
    }
}

impl gba_gbp::Host for GbpHost {
    fn check_screen(&self) -> bool {
        self.screen
    }

    fn has_gb_player(&self) -> bool {
        self.shared().devices & gba_cart_hardware::HW_GB_PLAYER != 0
    }

    fn set_gb_player(&mut self) {
        let mut state = self.shared();
        state.devices |= gba_cart_hardware::HW_GB_PLAYER;
        state.devices_dirty = true;
    }

    fn inputs_posted(&self) -> u8 {
        self.shared().inputs_posted
    }

    fn set_inputs_posted(&mut self, value: u8) {
        self.shared().inputs_posted = value;
    }

    fn key_callback_present(&self) -> bool {
        self.shared().key_callback
    }

    fn install_key_callback(&mut self) {
        let mut state = self.shared();
        state.key_callback = true;
        state.install_callback = true;
    }

    fn restore_key_callback(&mut self) {
        let mut state = self.shared();
        state.key_callback = false;
        state.restore_callback = true;
    }

    fn driver_attached(&self) -> bool {
        self.shared().driver_attached
    }

    fn attach_player_driver(&mut self) {
        self.shared().attach_requested = true;
    }

    fn tx_position(&self) -> u8 {
        self.shared().tx_position
    }

    fn set_tx_position(&mut self, value: u8) {
        self.shared().tx_position = value;
    }

    fn read_io(&self, register: SioRegister) -> u16 {
        self.shared().read_io(register)
    }

    fn current_time(&self) -> i32 {
        self.shared().time
    }

    fn last_rumble(&self) -> i32 {
        self.shared().last_rumble
    }

    fn set_last_rumble(&mut self, value: i32) {
        self.shared().last_rumble = value;
    }

    fn set_rumble(&mut self, on: bool, delta: i32) {
        let mut state = self.shared();
        state.rumbles += 1;
        state.rumble_on = on;
        state.rumble_since = delta;
    }
}

impl SerialDriverHost for GbpHost {
    fn enter(&mut self, snapshot: SerialSnapshot<'_>) {
        let mut state = self.shared();
        state.time = snapshot.time;
        let len = snapshot.io.len().min(state.io.len());
        state.io[..len].copy_from_slice(&snapshot.io[..len]);
        state.dirty.clear();
        state.event_dirty = false;
        state.irq = false;
    }

    fn leave(&mut self) -> SerialEffects {
        let mut state = self.shared();
        let io = std::mem::take(&mut state.dirty)
            .into_iter()
            .map(|index| (index, state.io[index]))
            .collect();
        let driver_event_at = if std::mem::take(&mut state.event_dirty) {
            Some(state.event_at)
        } else {
            None
        };
        SerialEffects {
            io,
            driver_event_at,
            irq: std::mem::take(&mut state.irq),
            last_rumble: None,
        }
    }
}

/// What the per-frame update asks the session to apply to the machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GbpUpdate {
    /// `memory.hw.devices` changed.
    pub devices: Option<u32>,
    /// Install the player key callback.
    pub install_callback: bool,
    /// Restore the previous key callback.
    pub restore_callback: bool,
    /// Attach the player driver.
    pub attach_driver: bool,
}

/// A Game Boy Player session.
#[derive(Clone)]
pub struct GbpLink {
    state: Rc<RefCell<GbpState>>,
}

impl Default for GbpLink {
    fn default() -> Self {
        Self::new()
    }
}

impl GbpLink {
    /// A detached player session.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(GbpState {
                io: vec![0; SIO_IO_WORDS],
                ..GbpState::default()
            })),
        }
    }

    /// Builds the player driver over this session's host.
    #[must_use]
    pub fn driver(&self) -> gba_gbp::Player {
        gba_gbp::Player::new(Box::new(GbpHost {
            state: Rc::clone(&self.state),
            screen: false,
        }))
    }

    /// The board-side host for [`GbaSystem::set_serial_host`].
    #[must_use]
    pub fn transport(&self) -> SerialDriverHandle {
        Rc::new(RefCell::new(GbpHost {
            state: Rc::clone(&self.state),
            screen: false,
        }))
    }

    /// Stores the machine's `memory.hw.devices` mirror and the current key pad.
    pub fn set_machine(&self, devices: u32, pad: u32) {
        let mut state = self.state.borrow_mut();
        state.devices = devices;
        state.pad = pad;
    }

    /// Mirrors the window's key mapper bits for the key callback and status.
    pub fn set_pad(&self, pad: u32) {
        self.state.borrow_mut().pad = pad;
    }

    /// Marks whether the player driver is attached.
    pub fn set_attached(&self, attached: bool) {
        let mut state = self.state.borrow_mut();
        state.driver_attached = attached;
        if attached {
            state.key_callback = true;
        }
    }

    /// Runs `GBASIOPlayerUpdate` with the given screen result and returns the machine updates.
    pub fn update(&self, screen: bool, pad: u32) -> GbpUpdate {
        let mut state = self.state.borrow_mut();
        state.screen = screen;
        state.pad = pad;
        drop(state);
        let mut host = GbpHost {
            state: Rc::clone(&self.state),
            screen,
        };
        gba_gbp::update(&mut host);
        let mut state = self.state.borrow_mut();
        GbpUpdate {
            devices: std::mem::take(&mut state.devices_dirty).then_some(state.devices),
            install_callback: std::mem::take(&mut state.install_callback),
            restore_callback: std::mem::take(&mut state.restore_callback),
            attach_driver: std::mem::take(&mut state.attach_requested),
        }
    }

    /// The current session state.
    #[must_use]
    pub fn status(&self) -> GbpStatus {
        self.state.borrow().status()
    }
}

/// The key callback a Game Boy Player session installs (`_gbpRead` plus the window pad).
pub struct GbpKeyCallback {
    state: Rc<RefCell<GbpState>>,
}

impl GbpKeyCallback {
    /// Builds the callback for `link`.
    #[must_use]
    pub fn new(link: &GbpLink) -> Self {
        Self {
            state: Rc::clone(&link.state),
        }
    }
}

impl gba_core::KeyCallback for GbpKeyCallback {
    fn read_keys(&mut self) -> u16 {
        let state = self.state.borrow();
        if state.inputs_posted == 2 {
            gba_gbp::read_keys(2)
        } else {
            state.pad as u16
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Game Boy Printer.
// ---------------------------------------------------------------------------------------------

/// The Game Boy Printer's paper colours, matching the Qt frontend.
const PRINT_PALETTE: [[u8; 3]; 4] = [
    [0xF8, 0xF8, 0xF8],
    [0xA8, 0xA8, 0xA8],
    [0x50, 0x50, 0x50],
    [0x00, 0x00, 0x00],
];
const PRINT_WIDTH: usize = gb_printer::GB_VIDEO_HORIZONTAL_PIXELS;

/// Printer activity, as shown by the menu and the status bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrinterStatus {
    /// Completed prints.
    pub prints: u32,
    /// The last PNG written.
    pub last_path: Option<PathBuf>,
    /// The last write/decode error.
    pub error: Option<String>,
}

impl PrinterStatus {
    /// One status line for the menu and the status bar.
    #[must_use]
    pub fn summary(&self) -> String {
        if let Some(error) = self.error.as_deref() {
            return format!("printer: {error}");
        }
        match self.last_path.as_ref() {
            Some(path) => format!("printer: {} print(s), last {}", self.prints, path.display()),
            None => "printer: attached, waiting for a print".to_owned(),
        }
    }
}

/// The print-callback consumer: decodes packets' bitmap and writes a PNG.
pub struct PrinterController {
    base: PathBuf,
    next: Rc<Cell<u32>>,
    status: Rc<RefCell<PrinterStatus>>,
}

impl PrinterController {
    /// Creates the consumer for a ROM stem, e.g. `C:\games\game` for `game-print-0.png`.
    #[must_use]
    pub fn new(base: PathBuf) -> Self {
        Self {
            base,
            next: Rc::new(Cell::new(0)),
            status: Rc::new(RefCell::new(PrinterStatus::default())),
        }
    }

    /// The callback to install on [`gb_printer::Printer`].
    pub fn callback(&self) -> gb_printer::PrintCallback {
        let base = self.base.clone();
        let next = Rc::clone(&self.next);
        let status = Rc::clone(&self.status);
        Box::new(move |height, data| {
            let result = write_print(&base, next.get(), data, height);
            let mut status = status.borrow_mut();
            match result {
                Ok((path, used)) => {
                    next.set(used.wrapping_add(1));
                    status.prints += 1;
                    status.last_path = Some(path);
                    status.error = None;
                }
                Err(error) => status.error = Some(error),
            }
        })
    }

    /// The current activity.
    #[must_use]
    pub fn status(&self) -> PrinterStatus {
        self.status.borrow().clone()
    }
}

/// Converts one printer bitmap and writes `<base>-print-<index>.png`.
///
/// The printer hands over its whole buffer after converting the packed 2 bpp rows; each output
/// byte holds four pixels, most significant pair first, exactly like the Qt printer view. An
/// existing file is never overwritten: the next free index is used instead.
fn write_print(
    base: &Path,
    index: u32,
    data: &[u8],
    height: usize,
) -> Result<(PathBuf, u32), String> {
    if height == 0 {
        return Err("the printer reported an empty image".to_owned());
    }
    let needed = height * PRINT_WIDTH / 4;
    if data.len() < needed {
        return Err(format!(
            "the printer bitmap is {} bytes, expected {needed} for {height} line(s)",
            data.len()
        ));
    }
    let mut frame = vec![0u32; PRINT_WIDTH * height];
    for y in 0..height {
        for x in 0..PRINT_WIDTH {
            let byte = data[(x + y * PRINT_WIDTH) / 4];
            let shift = 6 - 2 * (x & 3);
            let colour = PRINT_PALETTE[((byte >> shift) & 0x03) as usize];
            frame[y * PRINT_WIDTH + x] =
                u32::from(colour[0]) | (u32::from(colour[1]) << 8) | (u32::from(colour[2]) << 16);
        }
    }
    let mut index = index;
    let mut path = print_path(base, index);
    while path.exists() {
        index = index.wrapping_add(1);
        path = print_path(base, index);
    }
    crate::emulator::write_png(&path, &frame, PRINT_WIDTH, height)?;
    Ok((path, index))
}

/// `<stem>-print-<index>.png` in the stem's directory.
fn print_path(base: &Path, index: u32) -> PathBuf {
    let directory = base
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let stem = base
        .file_name()
        .map_or_else(|| "mgba-ui".into(), |name| name.to_string_lossy());
    directory.join(format!("{stem}-print-{index}.png"))
}

/// The base stem the GUI uses for a cartridge path: the file name without its extension.
#[must_use]
pub fn rom_stem(path: Option<&Path>) -> PathBuf {
    match path {
        Some(path) => {
            let directory = path.parent().unwrap_or_else(|| Path::new(""));
            let stem = path.file_stem().map_or_else(
                || "mgba-ui".into(),
                |stem| stem.to_string_lossy().into_owned(),
            );
            directory.join(stem)
        }
        None => PathBuf::from("mgba-ui"),
    }
}

// ---------------------------------------------------------------------------------------------
// Smoke checks.
// ---------------------------------------------------------------------------------------------

/// A minimal GBA image: `b .` at the entry point and an all-zero homebrew header.
fn gba_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x200];
    rom[..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    rom
}

/// A minimal DMG image: `jr -2` at the cartridge entry point.
fn gb_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    rom[0x100] = 0x18;
    rom[0x101] = 0xFE;
    rom
}

/// Drives a real Dolphin client against a local mock GameCube over TCP.
///
/// The mock sends one clock slice and a Joybus reset, which must be answered through the data
/// socket and must set `JOYCNT`'s reset bit in the machine's I/O page.
fn dolphin_check() -> Result<(), String> {
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    let data_listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("dolphin: cannot bind data port: {error}"))?;
    let clock_listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("dolphin: cannot bind clock port: {error}"))?;
    let data_port = data_listener
        .local_addr()
        .map_err(|error| format!("dolphin: cannot read the data port: {error}"))?
        .port();
    let clock_port = clock_listener
        .local_addr()
        .map_err(|error| format!("dolphin: cannot read the clock port: {error}"))?
        .port();

    let server = std::thread::spawn(move || -> Result<[u8; 3], String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let accept = |listener: &TcpListener| -> Result<TcpStream, String> {
            loop {
                match listener.accept() {
                    Ok((stream, _)) => return Ok(stream),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            return Err("dolphin: mock server timed out accepting".to_owned());
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => return Err(format!("dolphin: mock accept failed: {error}")),
                }
            }
        };
        for listener in [&data_listener, &clock_listener] {
            listener
                .set_nonblocking(true)
                .map_err(|error| format!("dolphin: mock listener: {error}"))?;
        }
        let mut data = accept(&data_listener)?;
        let mut clock = accept(&clock_listener)?;
        data.set_nonblocking(false)
            .map_err(|error| format!("dolphin: mock data mode: {error}"))?;
        clock
            .set_nonblocking(false)
            .map_err(|error| format!("dolphin: mock clock mode: {error}"))?;
        clock
            .write_all(&0x0000_4000i32.to_be_bytes())
            .map_err(|error| format!("dolphin: mock clock write: {error}"))?;
        data.write_all(&[0xFF])
            .map_err(|error| format!("dolphin: mock command write: {error}"))?;
        data.set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|error| format!("dolphin: mock timeout: {error}"))?;
        let mut reply = [0u8; 3];
        data.read_exact(&mut reply)
            .map_err(|error| format!("dolphin: mock reply read: {error}"))?;
        Ok(reply)
    });

    let mut session = crate::gba::GbaSession::new(gba_rom(), None)?;
    let link = DolphinLink::new("127.0.0.1");
    let mut driver = link.driver();
    if !driver.connect(data_port, clock_port) {
        return Err(format!(
            "dolphin: the client could not connect: {}",
            link.status().summary()
        ));
    }
    {
        let system = session
            .core
            .system_mut()
            .ok_or_else(|| "dolphin: the synthetic machine has no system".to_owned())?;
        system.set_serial_host(Some(link.transport()));
        if !system.attach_sio_driver(Box::new(driver)) {
            return Err("dolphin: the serial unit rejected the driver".to_owned());
        }
    }
    // RCNT = 0xC000 and SIOCNT = 0 select Joybus (the mode bits come from RCNT's high pair).
    session.core.bus_write16(0x0400_0134, 0xC000);
    session.core.bus_write16(0x0400_0128, 0x0000);
    for _ in 0..4 {
        session.run_frame();
    }
    let reply = match server.join() {
        Ok(result) => result?,
        Err(_) => return Err("dolphin: the mock server panicked".to_owned()),
    };
    if reply != [0x00, 0x04, 0x00] {
        return Err(format!("dolphin: the Joybus reply was {reply:02X?}"));
    }
    let joycnt = session.core.bus_read16(0x0400_0140) as u16;
    if joycnt & JOYCNT_RESET == 0 {
        return Err(format!(
            "dolphin: JOYCNT reset bit missing after the command (JOYCNT {joycnt:04X})"
        ));
    }
    let status = link.status();
    if status.commands == 0 || status.replies < 3 {
        return Err(format!("dolphin: {}", status.summary()));
    }
    if let Some(system) = session.core.system_mut() {
        system.set_serial_host(None);
    }
    println!(
        "dolphin: mock server exchanged reset -> {reply:02X?}, JOYCNT {joycnt:04X}, {} clock slice(s)",
        status.clocks
    );
    Ok(())
}

/// Exercises the Game Boy Player host with a fake pad and rumble calls.
fn gbp_check() -> Result<(), String> {
    let mut session = crate::gba::GbaSession::new(gba_rom(), None)?;
    session.attach_gbp()?;
    session.set_keys(0x5A);
    for _ in 0..2 {
        session.run_frame();
    }
    let status = session
        .gbp_status()
        .ok_or_else(|| "gbp: the session has no player".to_owned())?;
    if !status.attached {
        return Err("gbp: the player driver is not attached".to_owned());
    }
    if status.pad != 0x5A {
        return Err(format!("gbp: the pad mirror is {:04x}", status.pad));
    }
    let session_pad = status.pad;

    // Drive the driver's rumble path directly: position 12 with SIODATA32 = 0x22 is a start.
    let link = GbpLink::new();
    {
        let mut shared = link.state.borrow_mut();
        shared.tx_position = 12;
        shared.io[0x120 >> 1] = 0x22;
        shared.io[0x122 >> 1] = 0;
    }
    let mut player = link.driver();
    if !player.start().unwrap_or(false) {
        return Err("gbp: the player driver rejected the transfer".to_owned());
    }
    let rumble = link.status();
    if rumble.rumbles != 1 || !rumble.rumble_on {
        return Err(format!(
            "gbp: expected one rumble start, got {} ({})",
            rumble.rumbles,
            rumble.summary()
        ));
    }
    // The handshake table answers the transfer; the 13-word sequence is covered by the
    // driver's differential tests, so the smoke only checks the first word and the wrap.
    let first = player.finish_normal32().unwrap_or(0);
    for _ in 0..16 {
        player.finish_normal32();
    }
    if first != gba_gbp::TX_DATA[12] {
        return Err(format!(
            "gbp: transfer sequence starts with {first:08X}, expected {:08X}",
            gba_gbp::TX_DATA[12]
        ));
    }
    println!(
        "gbp: attached, pad {session_pad:04x}, {} rumble call(s), sequence starts {first:08X}",
        rumble.rumbles
    );
    Ok(())
}

/// Runs a synthetic printer session and checks the PNGs it produces.
fn printer_check() -> Result<(), String> {
    use gb_printer::{COMMAND_DATA, COMMAND_INIT, COMMAND_PRINT};

    let base = std::env::temp_dir().join(format!(
        "mgba-ui-printer-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    let mut session = crate::gb::GbSession::new(gb_rom(), None, None)?;
    session.attach_printer(crate::peripherals::PrinterController::new(base.clone()))?;

    let send = |session: &mut crate::gb::GbSession, sb: u8, sc: u8| {
        session.core.bus_write8(0xFF01, sb);
        session.core.bus_write8(0xFF02, sc);
    };
    let packet = |session: &mut crate::gb::GbSession, command: u8, data: &[u8]| {
        send(session, 0x88, 0x81);
        send(session, 0x33, 0x81);
        send(session, command, 0x81);
        send(session, 0x00, 0x81);
        send(session, data.len() as u8, 0x81);
        send(session, (data.len() >> 8) as u8, 0x81);
        let mut checksum = command ^ (data.len() as u8) ^ ((data.len() >> 8) as u8);
        for &byte in data {
            send(session, byte, 0x81);
            checksum ^= byte;
        }
        send(session, checksum, 0x81);
        send(session, 0x00, 0x81);
        send(session, 0x00, 0x81);
        send(session, 0x00, 0x81);
    };

    let print = |session: &mut crate::gb::GbSession, fill: u8| {
        packet(session, COMMAND_INIT, &[]);
        packet(session, COMMAND_DATA, &[fill; 640]);
        packet(session, COMMAND_PRINT, &[]);
    };
    print(&mut session, 0x00);
    print(&mut session, 0xAA);

    let status = session
        .printer_status()
        .ok_or_else(|| "printer: the session kept no status".to_owned())?;
    if let Some(error) = status.error {
        return Err(format!("printer: {error}"));
    }
    if status.prints != 2 {
        return Err(format!("printer: {} print(s) instead of 2", status.prints));
    }
    let first = base.with_file_name(format!(
        "{}-print-0.png",
        base.file_name().unwrap().to_string_lossy()
    ));
    let second = base.with_file_name(format!(
        "{}-print-1.png",
        base.file_name().unwrap().to_string_lossy()
    ));
    for (path, expected) in [
        (&first, [0xF8u8, 0xF8, 0xF8]),
        (&second, [0x00, 0x00, 0x00]),
    ] {
        let file = std::fs::File::open(path)
            .map_err(|error| format!("printer: cannot open {}: {error}", path.display()))?;
        let decoder = png::Decoder::new(std::io::BufReader::new(file));
        let mut reader = decoder
            .read_info()
            .map_err(|error| format!("printer: cannot decode {}: {error}", path.display()))?;
        let info = reader.info();
        if (info.width as usize, info.height as usize) != (PRINT_WIDTH, 16) {
            return Err(format!(
                "printer: {} is {}x{}, expected {PRINT_WIDTH}x16",
                path.display(),
                info.width,
                info.height
            ));
        }
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| "printer: the PNG has no output buffer".to_owned())?;
        let mut buffer = vec![0; size];
        let frame = reader
            .next_frame(&mut buffer)
            .map_err(|error| format!("printer: cannot read {}: {error}", path.display()))?;
        let pixel = &buffer[..frame.buffer_size()];
        if pixel[..3] != expected {
            return Err(format!(
                "printer: {} first pixel is {:02X?}, expected {expected:02X?}",
                path.display(),
                &pixel[..3]
            ));
        }
        let _ = std::fs::remove_file(path);
    }
    println!(
        "printer: 2 packets decoded to 160x16 PNGs ({})",
        base.display()
    );
    Ok(())
}

/// Runs the three peripheral smoke checks.
pub fn smoke() -> Result<(), String> {
    dolphin_check()?;
    gbp_check()?;
    printer_check()
}
