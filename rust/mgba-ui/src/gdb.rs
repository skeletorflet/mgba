//! The GDB remote stub window: `gdb-stub` on a dedicated thread, bridged to the emulator thread.
//!
//! `gdb-stub` speaks the GDB remote serial protocol over a `TcpListener` and reaches the machine
//! through [`gdb_stub::DebuggerCore`]. The cores are neither `Send` nor shared, so the stub runs
//! on its own thread with a proxy core: memory, register and step operations are posted as
//! [`Request`]s and serviced by the window's update pass against the live [`Emulator`]. Reads are
//! served from 256-byte caches and writes are batched, so a packet costs a handful of round trips
//! instead of one per byte, and the UI never blocks on the socket.
//!
//! Breakpoints and watchpoints are accepted and listed by the stub but not enforced by the
//! emulator's run loop: the GDB client owns them, and the window says so.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui;
use gdb_stub::{
    ArmCpu, Breakpoint, DebuggerCore, ExecutionMode, GdbStub, GdbWatchpointsBehavior, MemoryBlock,
    Watchpoint,
};

use crate::emulator::{Emulator, PlatformKind};

/// Bytes a single proxied memory read fetches.
const READ_BLOCK: u32 = 0x100;
/// Log lines kept by the window.
const MAX_LOG: usize = 200;
/// How long one update pass services stub requests.
const PUMP_BUDGET: Duration = Duration::from_millis(3);
/// Default port (`GDB_STUB`'s listen port in mGBA).
const DEFAULT_PORT: u16 = 2345;

/// A request from the stub thread to the emulator thread.
enum Request {
    Registers(Sender<([i32; 16], u32)>),
    WriteRegister {
        name: String,
        value: i32,
    },
    ReadBlock {
        address: u32,
        segment: i32,
        reply: Sender<Vec<u8>>,
    },
    WriteBlock(Vec<(u32, i32, u8)>),
    Step,
    Reset,
    Lookup {
        name: String,
        reply: Sender<Option<(i32, i32)>>,
    },
}

/// State the window reads while the stub thread runs.
#[derive(Default)]
struct Shared {
    log: VecDeque<String>,
    last_packet: String,
    last_error: Option<String>,
    listening: bool,
    connected: bool,
}

impl Shared {
    fn log(&mut self, line: impl Into<String>) {
        if self.log.len() >= MAX_LOG {
            self.log.pop_front();
        }
        self.log.push_back(line.into());
    }
}

/// The GDB proxy core: a register snapshot, a read cache and request channels.
struct ProxyCore {
    requests: Sender<Request>,
    cpu: ArmCpu,
    synced: ArmCpu,
    blocks: Arc<Mutex<Vec<MemoryBlock>>>,
    frame: Arc<AtomicU32>,
    read_cache: Vec<u8>,
    cache_start: u32,
    cache_segment: i32,
    cache_valid: bool,
    writes: Vec<(u32, i32, u8)>,
    breakpoints: Vec<Breakpoint>,
    watchpoints: Vec<Watchpoint>,
    next_id: i64,
}

impl ProxyCore {
    fn new(
        requests: Sender<Request>,
        blocks: Arc<Mutex<Vec<MemoryBlock>>>,
        frame: Arc<AtomicU32>,
    ) -> Self {
        Self {
            requests,
            cpu: ArmCpu::new(),
            synced: ArmCpu::new(),
            blocks,
            frame,
            read_cache: Vec::new(),
            cache_start: 0,
            cache_segment: -1,
            cache_valid: false,
            writes: Vec::new(),
            breakpoints: Vec::new(),
            watchpoints: Vec::new(),
            next_id: 1,
        }
    }

    fn exchange<T>(&self, build: impl FnOnce(Sender<T>) -> Request) -> Option<T> {
        let (sender, receiver) = mpsc::channel();
        self.requests.send(build(sender)).ok()?;
        receiver.recv().ok()
    }

    /// Pulls the live register file into the snapshot GDB edits.
    fn sync_cpu(&mut self) {
        let Some((gprs, cpsr)) = self.exchange(Request::Registers) else {
            return;
        };
        self.cpu.gprs = gprs;
        self.cpu.cpsr = cpsr;
        self.cpu.execution_mode = if cpsr & 0x20 != 0 {
            ExecutionMode::Thumb
        } else {
            ExecutionMode::Arm
        };
        self.synced = self.cpu.clone();
    }

    /// Pushes GDB's register writes back to the machine and batches pending memory writes.
    fn flush(&mut self) {
        for index in 0..16 {
            if self.cpu.gprs[index] != self.synced.gprs[index] {
                let _ = self.requests.send(Request::WriteRegister {
                    name: format!("r{index}"),
                    value: self.cpu.gprs[index],
                });
            }
        }
        if self.cpu.cpsr != self.synced.cpsr {
            let _ = self.requests.send(Request::WriteRegister {
                name: "cpsr".to_owned(),
                value: self.cpu.cpsr as i32,
            });
        }
        self.synced = self.cpu.clone();
        if !self.writes.is_empty() {
            let writes = std::mem::take(&mut self.writes);
            let _ = self.requests.send(Request::WriteBlock(writes));
        }
    }

    fn invalidate(&mut self) {
        self.cache_valid = false;
    }
}

impl DebuggerCore for ProxyCore {
    fn cpu(&mut self) -> &mut ArmCpu {
        &mut self.cpu
    }

    fn step(&mut self) {
        self.invalidate();
        let _ = self.requests.send(Request::Step);
        self.sync_cpu();
    }

    fn reset(&mut self) {
        self.invalidate();
        let _ = self.requests.send(Request::Reset);
        self.sync_cpu();
    }

    fn frame_counter(&self) -> u32 {
        self.frame.load(Ordering::Relaxed)
    }

    fn read8(&mut self, address: u32, segment: i32) -> u8 {
        let in_cache = self.cache_valid
            && self.cache_segment == segment
            && address >= self.cache_start
            && address - self.cache_start < self.read_cache.len() as u32;
        if !in_cache {
            let start = address & !(READ_BLOCK - 1);
            self.read_cache = self
                .exchange(|reply| Request::ReadBlock {
                    address: start,
                    segment,
                    reply,
                })
                .unwrap_or_default();
            self.cache_start = start;
            self.cache_segment = segment;
            self.cache_valid = true;
        }
        let offset = address.wrapping_sub(self.cache_start) as usize;
        self.read_cache.get(offset).copied().unwrap_or(0)
    }

    fn write8(&mut self, address: u32, segment: i32, value: u8) {
        self.writes.push((address, segment, value));
        self.invalidate();
    }

    fn list_memory_blocks(&self) -> Vec<MemoryBlock> {
        self.blocks
            .lock()
            .map(|blocks| blocks.clone())
            .unwrap_or_default()
    }

    fn set_breakpoint(&mut self, _owner: Option<usize>, breakpoint: &Breakpoint) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.breakpoints.push(Breakpoint {
            id,
            ..breakpoint.clone()
        });
        id
    }

    fn set_watchpoint(&mut self, _owner: Option<usize>, watchpoint: &Watchpoint) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.watchpoints.push(Watchpoint {
            id,
            ..watchpoint.clone()
        });
        id
    }

    fn list_breakpoints(&self) -> Vec<Breakpoint> {
        self.breakpoints.clone()
    }

    fn list_watchpoints(&self) -> Vec<Watchpoint> {
        self.watchpoints.clone()
    }

    fn clear_breakpoint(&mut self, id: i64) -> bool {
        let before = self.breakpoints.len();
        self.breakpoints.retain(|point| point.id != id);
        if self.breakpoints.len() != before {
            return true;
        }
        let before = self.watchpoints.len();
        self.watchpoints.retain(|point| point.id != id);
        self.watchpoints.len() != before
    }

    fn lookup_identifier(&mut self, name: &str) -> Option<(i32, i32)> {
        let name = name.to_owned();
        self.exchange(move |reply| Request::Lookup { name, reply })?
    }
}

/// A running stub thread and the channel its proxy posts requests on.
pub struct Session {
    thread: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    /// `None` after shutdown, so the proxy's pending requests are dropped before the join.
    requests: Option<Receiver<Request>>,
    shared: Arc<Mutex<Shared>>,
    frame: Arc<AtomicU32>,
    port: u16,
}

impl Session {
    /// Binds `port` and starts the stub thread; waits for the listener to come up.
    ///
    /// # Errors
    ///
    /// Returns the bind error (including a port conflict) or a thread spawn failure.
    pub fn start(
        host: IpAddr,
        port: u16,
        emulator: Option<&Rc<RefCell<Emulator>>>,
    ) -> Result<Self, String> {
        let address = SocketAddr::new(host, port);
        // Bind once on the caller's thread so a conflict is reported synchronously.
        let probe = TcpListener::bind(address)
            .map_err(|error| format!("cannot bind {address}: {error}"))?;
        drop(probe);

        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let frame = Arc::new(AtomicU32::new(0));
        let (request_tx, request_rx) = mpsc::channel();
        let (startup_tx, startup_rx) = mpsc::channel();
        let blocks = Arc::new(Mutex::new(match emulator {
            Some(emulator) => emulator
                .borrow_mut()
                .memory_blocks()
                .into_iter()
                .map(|block| MemoryBlock {
                    id: block.id,
                    start: block.start,
                    end: block.end,
                    size: block.size,
                    flags: block.flags.0,
                })
                .collect(),
            None => Vec::new(),
        }));
        let thread_shared = Arc::clone(&shared);
        let thread_stop = Arc::clone(&stop);
        let thread_blocks = Arc::clone(&blocks);
        let thread_frame = Arc::clone(&frame);
        let thread = thread::Builder::new()
            .name("mgba-gdb-stub".to_owned())
            .spawn(move || {
                let mut stub =
                    GdbStub::new(ProxyCore::new(request_tx, thread_blocks, thread_frame));
                if let Err(error) = stub.listen(
                    port,
                    Some(host),
                    GdbWatchpointsBehavior::OverrideLogicAnyWrite,
                ) {
                    if let Ok(mut shared) = thread_shared.lock() {
                        shared.last_error = Some(format!("cannot listen on {address}: {error}"));
                    }
                    let _ = startup_tx.send(Err(format!("cannot listen on {address}: {error}")));
                    return;
                }
                {
                    let mut shared = thread_shared.lock().expect("gdb status lock");
                    shared.listening = true;
                    shared.log(format!("listening on {address}"));
                }
                let _ = startup_tx.send(Ok(()));
                let mut connected = false;
                while !thread_stop.load(Ordering::Relaxed) {
                    if stub.is_connected() {
                        stub.core_mut().sync_cpu();
                    }
                    let received = stub.update(0);
                    stub.core_mut().flush();
                    let now_connected = stub.is_connected();
                    let mut shared = thread_shared.lock().expect("gdb status lock");
                    if now_connected != connected {
                        connected = now_connected;
                        shared.connected = now_connected;
                        shared.log(if now_connected {
                            "client connected"
                        } else {
                            "client disconnected"
                        });
                    }
                    if received && !stub.outgoing.is_empty() {
                        let outgoing = String::from_utf8_lossy(&stub.outgoing).into_owned();
                        shared.last_packet = outgoing.chars().take(96).collect();
                    }
                    drop(shared);
                    thread::sleep(Duration::from_millis(2));
                }
                stub.shutdown();
                if let Ok(mut shared) = thread_shared.lock() {
                    shared.listening = false;
                    shared.connected = false;
                    shared.log("stopped");
                }
            })
            .map_err(|error| format!("cannot start the GDB stub thread: {error}"))?;

        match startup_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(())) => Ok(Self {
                thread: Some(thread),
                stop,
                requests: Some(request_rx),
                shared,
                frame,
                port,
            }),
            Ok(Err(message)) => {
                let _ = thread.join();
                Err(message)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                drop(request_rx);
                let _ = thread.join();
                Err("the GDB stub thread did not start".to_owned())
            }
        }
    }

    /// The bound port.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Whether the stub is listening.
    #[must_use]
    pub fn is_listening(&self) -> bool {
        self.shared
            .lock()
            .map(|shared| shared.listening)
            .unwrap_or(false)
    }

    /// A snapshot of the status the window and the smoke check display.
    #[must_use]
    pub fn status(&self) -> Status {
        self.shared.lock().map_or_else(
            |_| Status::default(),
            |shared| Status {
                listening: shared.listening,
                connected: shared.connected,
                log: shared.log.iter().cloned().collect(),
                last_packet: shared.last_packet.clone(),
                last_error: shared.last_error.clone(),
            },
        )
    }

    /// Services the stub's queued core requests against the live machine.
    pub fn pump(&self, emulator: Option<&Rc<RefCell<Emulator>>>) {
        let Some(requests) = self.requests.as_ref() else {
            return;
        };
        let Some(emulator) = emulator else {
            // Without a machine every request still has to be answered or the stub thread
            // stays blocked; hand back empty values.
            while let Ok(request) = requests.try_recv() {
                answer_without_core(request);
            }
            return;
        };
        self.frame
            .store(emulator.borrow().frame_counter(), Ordering::Relaxed);
        let deadline = Instant::now() + PUMP_BUDGET;
        loop {
            match requests.try_recv() {
                Ok(request) => answer(request, emulator),
                Err(TryRecvError::Empty) => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    thread::yield_now();
                }
                Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    /// Stops the listener and joins the thread.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Dropping the receiver unblocks a proxy waiting for a reply.
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Answers one request from the live machine.
fn answer(request: Request, emulator: &Rc<RefCell<Emulator>>) {
    let mut emulator = emulator.borrow_mut();
    match request {
        Request::Registers(reply) => {
            let mut gprs = [0i32; 16];
            for (index, register) in gprs.iter_mut().enumerate() {
                *register = emulator.read_register(&format!("r{index}")).unwrap_or(0);
            }
            let cpsr = emulator.read_register("cpsr").unwrap_or(0) as u32;
            let _ = reply.send((gprs, cpsr));
        }
        Request::WriteRegister { name, value } => {
            emulator.write_register(&name, value);
        }
        Request::ReadBlock {
            address,
            segment,
            reply,
        } => {
            let bytes = (0..READ_BLOCK)
                .map(|offset| emulator.raw_read8(address.wrapping_add(offset), segment) as u8)
                .collect();
            let _ = reply.send(bytes);
        }
        Request::WriteBlock(writes) => {
            for (address, segment, value) in writes {
                emulator.raw_write8(address, segment, value);
            }
        }
        Request::Step => emulator.step(),
        Request::Reset => emulator.reset(),
        Request::Lookup { name, reply } => {
            let _ = reply.send(emulator.read_register(&name).map(|value| (value, -1)));
        }
    }
}

/// Answers a request when no machine is loaded, so the stub thread never wedges.
fn answer_without_core(request: Request) {
    match request {
        Request::Registers(reply) => {
            let _ = reply.send(([0; 16], 0));
        }
        Request::ReadBlock { reply, .. } => {
            let _ = reply.send(Vec::new());
        }
        Request::Lookup { reply, .. } => {
            let _ = reply.send(None);
        }
        Request::WriteRegister { .. } | Request::WriteBlock(_) | Request::Step | Request::Reset => {
        }
    }
}

/// What the window shows about the running stub.
#[derive(Clone, Debug, Default)]
pub struct Status {
    /// Listener open.
    pub listening: bool,
    /// Client attached.
    pub connected: bool,
    /// Connection and error log, oldest first.
    pub log: Vec<String>,
    /// Payload of the last packet the stub answered.
    pub last_packet: String,
    /// Last error.
    pub last_error: Option<String>,
}

/// The GDB stub dialog.
pub struct Window {
    /// Whether the window is open.
    pub open: bool,
    host: String,
    port: String,
    session: Option<Session>,
    message: Option<String>,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            open: false,
            host: "127.0.0.1".to_owned(),
            port: DEFAULT_PORT.to_string(),
            session: None,
            message: None,
        }
    }
}

impl Window {
    /// A closed window.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the stub is currently running.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.session.is_some()
    }

    /// Starts the stub with the host and port fields.
    pub fn start(&mut self, emulator: Option<&Rc<RefCell<Emulator>>>) -> Result<(), String> {
        if let Some(session) = self.session.as_ref() {
            return Err(format!("already listening on port {}", session.port()));
        }
        let Some(emulator) = emulator else {
            return Err("open a ROM before starting the GDB stub".to_owned());
        };
        if emulator.borrow().kind() != PlatformKind::Gba {
            return Err("the GDB stub is ARM-only; open a Game Boy Advance cartridge".to_owned());
        }
        let host_text = self.host.trim();
        let host: IpAddr = if host_text.eq_ignore_ascii_case("localhost") {
            IpAddr::from([127, 0, 0, 1])
        } else {
            host_text
                .parse()
                .map_err(|_| format!("invalid host {host_text:?}"))?
        };
        let port: u16 = self
            .port
            .trim()
            .parse()
            .map_err(|_| format!("invalid port {:?}", self.port.trim()))?;
        let session = Session::start(host, port, Some(emulator))?;
        self.port = port.to_string();
        self.session = Some(session);
        self.message = None;
        Ok(())
    }

    /// Stops the stub.
    pub fn stop(&mut self) {
        if let Some(session) = self.session.take() {
            session.stop();
        }
    }

    /// Services the running stub's core requests.
    pub fn pump(&self, emulator: Option<&Rc<RefCell<Emulator>>>) {
        if let Some(session) = self.session.as_ref() {
            session.pump(emulator);
        }
    }

    /// The window.
    pub fn window(&mut self, ctx: &egui::Context, emulator: Option<&Rc<RefCell<Emulator>>>) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new("GDB stub")
            .open(&mut open)
            .resizable(false)
            .default_size([560.0, 420.0])
            .show(ctx, |ui| {
                ui.label(
                    "GDB remote serial protocol over TCP. Breakpoints and watchpoints are \
                     managed by the GDB client; stepping and memory access go through the \
                     running machine.",
                );
                let gba =
                    emulator.is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gba);
                ui.horizontal(|ui| {
                    ui.label("Host:");
                    ui.add(egui::TextEdit::singleline(&mut self.host).desired_width(120.0));
                    ui.label("Port:");
                    ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(60.0));
                    if !self.is_running() {
                        if ui
                            .add_enabled(gba, egui::Button::new("Start"))
                            .on_disabled_hover_text(
                                "the stub is ARM-only; open a Game Boy Advance cartridge",
                            )
                            .clicked()
                            && let Err(message) = self.start(emulator)
                        {
                            self.message = Some(message);
                        }
                    } else if ui.button("Stop").clicked() {
                        self.stop();
                    }
                });
                if !gba {
                    ui.colored_label(
                        egui::Color32::from_rgb(0xE0, 0xA0, 0x30),
                        "The GDB stub needs a Game Boy Advance cartridge (the port is ARM-only).",
                    );
                }
                let status = self.session.as_ref().map(Session::status);
                if let Some(status) = status.as_ref() {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            if status.listening {
                                egui::Color32::LIGHT_GREEN
                            } else {
                                egui::Color32::LIGHT_RED
                            },
                            if status.listening {
                                "listening"
                            } else {
                                "stopped"
                            },
                        );
                        ui.separator();
                        ui.label(if status.connected {
                            "client connected"
                        } else {
                            "waiting for a client"
                        });
                    });
                    if !status.last_packet.is_empty() {
                        ui.monospace(format!("last packet: {}", status.last_packet));
                    }
                    if let Some(error) = status.last_error.as_ref() {
                        ui.colored_label(egui::Color32::LIGHT_RED, error);
                    }
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height(240.0)
                        .stick_to_bottom(true)
                        .id_salt("gdb_log")
                        .show(ui, |ui| {
                            for line in &status.log {
                                ui.monospace(line);
                            }
                        });
                } else {
                    ui.label("Stopped.");
                }
                if let Some(message) = self.message.as_ref() {
                    ui.colored_label(egui::Color32::LIGHT_RED, message);
                }
            });
        self.open = open;
        if !open {
            self.stop();
        }
    }
}

/// A free loopback port, reserved once and released for the stub to bind.
fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("cannot reserve a GDB test port: {error}"))?;
    listener
        .local_addr()
        .map(|address| address.port())
        .map_err(|error| format!("cannot read the GDB test port: {error}"))
}

/// Exercises the window's start/stop path against a live machine (GBA) and its guards (GB).
pub fn window_smoke(core: Option<&Rc<RefCell<Emulator>>>) -> Result<String, String> {
    let port = free_port()?;
    let mut window = Window::new();
    window.host = "127.0.0.1".to_owned();
    window.port = port.to_string();
    let gba = core.is_some_and(|core| core.borrow().kind() == PlatformKind::Gba);
    if !gba {
        return match window.start(core) {
            Ok(()) => {
                window.stop();
                Err("the GDB window started without a Game Boy Advance cartridge".to_owned())
            }
            Err(message) if message.contains("ARM") => {
                Ok("gdb window: refused on Game Boy (the stub is ARM-only)".to_owned())
            }
            Err(message) => Err(format!("the GDB window failed unexpectedly: {message}")),
        };
    }
    window.start(core)?;
    if !window.is_running() {
        return Err("the GDB window reported no session after start".to_owned());
    }
    window.stop();
    if window.is_running() {
        return Err("the GDB window kept its session after stop".to_owned());
    }
    // The port is released by stop, so a second start on it must work.
    window.start(core)?;
    let running = window.is_running();
    window.stop();
    if !running {
        return Err("the GDB window could not restart on the released port".to_owned());
    }
    Ok(format!(
        "gdb window: start/stop/restart on 127.0.0.1:{port}"
    ))
}

/// Starts two sessions on one port (the second must fail), then stops the first.
pub fn smoke() -> Result<String, String> {
    let port = free_port()?;
    let host = IpAddr::from([127, 0, 0, 1]);
    let session = Session::start(host, port, None)
        .map_err(|error| format!("the GDB stub did not bind port {port}: {error}"))?;
    if !session.is_listening() {
        session.stop();
        return Err(format!("the GDB stub is not listening on port {port}"));
    }
    let conflict = Session::start(host, port, None);
    let conflict_message = match conflict {
        Ok(session) => {
            session.stop();
            None
        }
        Err(message) => Some(message),
    };
    if conflict_message.is_none() {
        session.stop();
        return Err(format!(
            "the GDB stub opened port {port} twice instead of reporting a conflict"
        ));
    }

    // A client connect must show up in the connection log.
    let client = TcpStream::connect((host, port)).ok();
    let mut connected = false;
    for _ in 0..100 {
        if session
            .status()
            .log
            .iter()
            .any(|line| line == "client connected")
        {
            connected = true;
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    drop(client);
    let conflict_message = conflict_message.unwrap_or_default();
    let status = session.status();
    session.stop();
    if !connected {
        return Err(format!(
            "the GDB stub did not log the client connection: {:?}",
            status.log
        ));
    }
    Ok(format!(
        "gdb: listened on 127.0.0.1:{port}, logged the client, stopped; second bind \
         rejected ({conflict_message})"
    ))
}
