//! Port of `src/debugger/gdb-stub.c`.
//!
//! The stub is a [`DebuggerCore`] client that speaks the GDB remote serial
//! protocol over a TCP listener. Packet framing, checksums, acknowledgements,
//! register/memory access, breakpoints, `vCont`, `vFile` and the query packets
//! implemented by mGBA are reproduced here. The only platform seam is the
//! core trait; the C code's ARM-specific casts are replaced by
//! [`DebuggerCore::cpu`].

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};

use crate::debugger::{
    Breakpoint, BreakpointType, DebuggerCore, EntryInfo, EntryKind, EntryReason, MEMORY_MAPPED,
    MEMORY_WORM, MEMORY_WRITE, Watchpoint, WatchpointType,
};

/// `GDB_STUB_MAX_LINE`.
pub const GDB_STUB_MAX_LINE: usize = 1400;
/// `GDB_STUB_INTERVAL`.
pub const GDB_STUB_INTERVAL: i32 = 32;

/// Maximum payload that fits between `$` and `#xx\0`.
const MAX_PAYLOAD: usize = GDB_STUB_MAX_LINE - 6;
/// Command size GDB cannot exceed.
const MAX_TRANSFER: usize = 512;

const SIGINT: i32 = 2;
const SIGILL: i32 = 4;
const SIGTRAP: i32 = 5;

const GBA_SIZE_BIOS: u32 = 0x0000_4000;

const TARGET_XML: &[u8] = b"<target version=\"1.0\">\
<architecture>armv4t</architecture>\
<osabi>none</osabi>\
<feature name=\"org.gnu.gdb.arm.core\">\
<reg name=\"r0\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r1\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r2\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r3\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r4\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r5\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r6\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r7\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r8\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r9\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r10\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r11\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"r12\" bitsize=\"32\" type=\"uint32\"/>\
<reg name=\"sp\" bitsize=\"32\" type=\"data_ptr\"/>\
<reg name=\"lr\" bitsize=\"32\"/>\
<reg name=\"pc\" bitsize=\"32\" type=\"code_ptr\"/>\
<flags id=\"cpsr_flags\" size=\"4\">\
<field name=\"N\" start=\"31\" end=\"31\"/>\
<field name=\"Z\" start=\"30\" end=\"30\"/>\
<field name=\"C\" start=\"29\" end=\"29\"/>\
<field name=\"V\" start=\"28\" end=\"28\"/>\
<field name=\"I\" start=\"7\" end=\"7\"/>\
<field name=\"F\" start=\"6\" end=\"6\"/>\
<field name=\"T\" start=\"5\" end=\"5\"/>\
<field name=\"M\" start=\"0\" end=\"4\"/>\
</flags>\
<reg name=\"cpsr\" bitsize=\"32\" regnum=\"25\" type=\"cpsr_flags\"/>\
</feature>\
</target>";

/// Acknowledgement state (`enum GDBStubAckState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GdbAckState {
    /// Waiting for the peer's ack/nak.
    Pending = 0,
    /// Peer acknowledged the last packet.
    Received,
    /// Peer rejected the last packet.
    NakReceived,
    /// No acknowledgements are expected or sent.
    Off,
}

/// Watchpoint sentinel behaviour (`enum GDBWatchpointsBehvaior`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum GdbWatchpointsBehavior {
    /// `watch`/`rwatch`/`awatch` logic handled by GDB.
    #[default]
    StandardLogic = 0,
    /// mGBA overrides change detection.
    OverrideLogic,
    /// mGBA overrides and treats every write as a change.
    OverrideLogicAnyWrite,
}

/// Protocol error codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GdbError {
    /// `E06`: malformed arguments.
    BadArguments = 0x06,
    /// `E07`: command not supported.
    UnsupportedCommand = 0x07,
}

impl GdbError {
    const fn code(self) -> u8 {
        self as u8
    }
}

/// GDB remote stub.
pub struct GdbStub<C: DebuggerCore> {
    core: C,
    listener: Option<TcpListener>,
    connection: Option<TcpStream>,
    /// Last outgoing payload (without framing).
    pub outgoing: Vec<u8>,
    /// Raw bytes of the last write, including `+`/`-` or framing.
    pub last_bytes: Vec<u8>,
    /// Cached `qXfer:memory-map` document.
    pub memory_map_xml: String,
    /// Acknowledgement state.
    pub line_ack: GdbAckState,
    /// Whether the client negotiated `swbreak+`.
    pub supports_swbreak: bool,
    /// Whether the client negotiated `hwbreak+`.
    pub supports_hwbreak: bool,
    /// Watchpoint semantics selected at listen time.
    pub watchpoints_behavior: GdbWatchpointsBehavior,
    /// Paused flag (the module half of `mDebuggerModule`).
    pub is_paused: bool,
    /// Callback flag (the module half of `mDebuggerModule`).
    pub needs_callback: bool,
}

impl<C: DebuggerCore> GdbStub<C> {
    /// Create a stub around a core. No socket is open yet.
    pub fn new(core: C) -> Self {
        Self {
            core,
            listener: None,
            connection: None,
            outgoing: Vec::new(),
            last_bytes: Vec::new(),
            memory_map_xml: String::new(),
            line_ack: GdbAckState::Pending,
            supports_swbreak: false,
            supports_hwbreak: false,
            watchpoints_behavior: GdbWatchpointsBehavior::StandardLogic,
            is_paused: false,
            needs_callback: false,
        }
    }

    /// Borrow the core.
    #[must_use]
    pub fn core(&self) -> &C {
        &self.core
    }

    /// Mutably borrow the core.
    pub fn core_mut(&mut self) -> &mut C {
        &mut self.core
    }

    /// Whether a listener is open.
    #[must_use]
    pub fn is_listening(&self) -> bool {
        self.listener.is_some()
    }

    /// Whether a client is connected.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.connection.is_some()
    }

    /// Open the TCP listener. Mirrors `GDBStubListen`.
    ///
    /// # Errors
    ///
    /// Returns the OS error when the address cannot be bound.
    pub fn listen(
        &mut self,
        port: u16,
        bind_address: Option<IpAddr>,
        watchpoints_behavior: GdbWatchpointsBehavior,
    ) -> std::io::Result<()> {
        if self.listener.is_some() {
            self.shutdown();
        }
        let address = SocketAddr::new(
            bind_address.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            port,
        );
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        self.listener = Some(listener);
        self.watchpoints_behavior = watchpoints_behavior;
        self.memory_map_xml.clear();
        Ok(())
    }

    /// Send `W00`, drop the connection and clear the paused flags
    /// (`GDBStubHangup`).
    pub fn hangup(&mut self) {
        self.send_message(b"W00");
        self.connection = None;
        self.needs_callback = false;
        self.is_paused = false;
    }

    /// Hang up and close the listener (`GDBStubShutdown`).
    pub fn shutdown(&mut self) {
        self.hangup();
        self.listener = None;
    }

    /// Poll the socket once (`GDBStubUpdate`).
    ///
    /// Returns whether any bytes were received and processed. `timeout_ms` is
    /// applied as a read timeout on an established connection.
    pub fn update(&mut self, timeout_ms: i32) -> bool {
        if self.listener.is_none() {
            self.needs_callback = false;
            self.is_paused = false;
            return false;
        }

        if self.connection.is_none() {
            let Some(listener) = &self.listener else {
                return false;
            };
            match listener.accept() {
                Ok((stream, _)) => {
                    if stream.set_nonblocking(true).is_err() || stream.set_nodelay(true).is_err() {
                        self.connection_lost();
                        return false;
                    }
                    self.connection = Some(stream);
                    self.enter_attached();
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => return false,
                Err(_) => {
                    self.connection_lost();
                    return false;
                }
            }
        }

        let Some(mut stream) = self.connection.take() else {
            return false;
        };
        if timeout_ms > 0 {
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(
                u64::try_from(timeout_ms).unwrap_or(0),
            )));
        }
        let mut buffer = [0u8; GDB_STUB_MAX_LINE - 1];
        let result = stream.read(&mut buffer);
        // Restore blocking semantics for subsequent zero-timeout polls.
        if timeout_ms > 0 {
            let _ = stream.set_read_timeout(None);
        }
        match result {
            Ok(0) => {
                self.connection = Some(stream);
                self.connection_lost();
                false
            }
            Ok(length) => {
                self.connection = Some(stream);
                let mut position = 0;
                while position < length {
                    position += self.parse_message(&buffer[position..length]);
                }
                true
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                self.connection = Some(stream);
                false
            }
            Err(error) if error.kind() == ErrorKind::TimedOut => {
                self.connection = Some(stream);
                false
            }
            Err(_) => {
                self.connection = Some(stream);
                self.connection_lost();
                false
            }
        }
    }

    fn connection_lost(&mut self) {
        self.hangup();
    }

    fn enter_attached(&mut self) {
        // `DEBUGGER_ENTER_ATTACHED` produces no stop reply.
        self.is_paused = true;
    }

    /// Send a stop reply for an entry event (`_gdbStubEntered`).
    pub fn enter(&mut self, reason: EntryReason, info: Option<&EntryInfo>) {
        self.is_paused = true;
        if let Some(reply) = self.stop_reply(reason, info) {
            self.send_message(&reply);
        }
    }

    fn stop_reply(&self, reason: EntryReason, info: Option<&EntryInfo>) -> Option<Vec<u8>> {
        match reason {
            EntryReason::Manual => Some(format!("S{SIGINT:02x}").into_bytes()),
            EntryReason::Breakpoint => {
                if self.supports_hwbreak && self.supports_swbreak {
                    if let Some(info) = info {
                        let kind = match info.kind {
                            EntryKind::Breakpoint { break_type, .. } => break_type,
                            _ => BreakpointType::Hardware,
                        };
                        let letter = if kind == BreakpointType::Software {
                            's'
                        } else {
                            'h'
                        };
                        Some(format!("T{SIGTRAP:02x}{letter}wbreak:;").into_bytes())
                    } else {
                        Some(format!("S{SIGTRAP:02x}k").into_bytes())
                    }
                } else {
                    Some(format!("S{SIGTRAP:02x}k").into_bytes())
                }
            }
            EntryReason::Watchpoint => {
                let Some(info) = info else {
                    return Some(format!("S{SIGTRAP:02x}").into_bytes());
                };
                let watch_type = match info.kind {
                    EntryKind::Watchpoint { watch_type, .. } => watch_type,
                    _ => WatchpointType::Write,
                };
                if self.watchpoints_behavior != GdbWatchpointsBehavior::StandardLogic
                    && watch_type.includes_write()
                {
                    // Bypass GDB's internal change check; mGBA owns the logic.
                    return Some(format!("S{SIGTRAP:02x}").into_bytes());
                }
                let kind = match watch_type {
                    WatchpointType::Write | WatchpointType::WriteChange => "watch",
                    WatchpointType::Read => "rwatch",
                    WatchpointType::ReadWrite => "awatch",
                    WatchpointType::Change => "",
                };
                Some(format!("T{SIGTRAP:02x}{kind}:{:08x};", info.address).into_bytes())
            }
            EntryReason::IllegalOp => Some(format!("S{SIGILL:02x}").into_bytes()),
            EntryReason::Attached | EntryReason::Stack => None,
        }
    }

    fn send_raw(&mut self, bytes: &[u8]) {
        self.last_bytes = bytes.to_vec();
        if let Some(connection) = &mut self.connection {
            let _ = connection.write_all(bytes);
        }
    }

    fn send_message(&mut self, payload: &[u8]) {
        if self.line_ack != GdbAckState::Off {
            self.line_ack = GdbAckState::Pending;
        }
        let payload = &payload[..payload.len().min(MAX_PAYLOAD)];
        let mut checksum = 0u8;
        for &byte in payload {
            checksum = checksum.wrapping_add(byte);
        }
        let mut packet = Vec::with_capacity(payload.len() + 6);
        packet.push(b'$');
        packet.extend_from_slice(payload);
        packet.push(b'#');
        packet.push(hex_digit(checksum >> 4));
        packet.push(hex_digit(checksum & 0xF));
        self.outgoing = payload.to_vec();
        self.send_raw(&packet);
    }

    fn send_text(&mut self, text: &str) {
        self.send_message(text.as_bytes());
    }

    fn error(&mut self, error: GdbError) {
        self.send_text(&format!("E{:02x}", error.code()));
    }

    fn ack(&mut self) {
        if self.line_ack != GdbAckState::Off {
            self.send_raw(b"+");
        }
    }

    fn nak(&mut self) {
        self.send_raw(b"-");
    }

    /// Parse one message starting at `message`.
    ///
    /// Returns the number of bytes consumed. Handlers leave the unframed
    /// reply in [`GdbStub::outgoing`] and the raw bytes in
    /// [`GdbStub::last_bytes`], which makes protocol behaviour testable
    /// without a socket.
    pub fn parse_message(&mut self, message: &[u8]) -> usize {
        let Some(&first) = message.first() else {
            self.nak();
            return 1;
        };
        let content = match first {
            b'+' => {
                self.line_ack = GdbAckState::Received;
                return 1;
            }
            b'-' => {
                self.line_ack = GdbAckState::NakReceived;
                return 1;
            }
            b'\x03' => {
                self.is_paused = true;
                self.enter(EntryReason::Manual, None);
                return 1;
            }
            b'$' => &message[1..],
            _ => {
                self.nak();
                return 1;
            }
        };

        let Some(hash) = content.iter().position(|&byte| byte == b'#') else {
            self.nak();
            return 1 + content.len();
        };
        if hash + 1 >= content.len() {
            self.nak();
            return 1 + hash + 1;
        }
        if hash + 2 >= content.len() {
            self.nak();
            return 1 + hash + 2;
        }

        let mut checksum = 0u8;
        for &byte in &content[..hash] {
            checksum = checksum.wrapping_add(byte);
        }
        let network = hex2int(&content[hash + 1..], 2);
        if network != u32::from(checksum) {
            self.nak();
            return 1 + hash + 3;
        }

        self.ack();
        let tail = &content[..hash + 3];
        let message_type = tail[0];
        let body = &tail[1..];
        self.dispatch(message_type, body);
        1 + hash + 3
    }

    fn dispatch(&mut self, message_type: u8, body: &[u8]) {
        match message_type {
            b'?' => self.send_text(&format!("S{SIGINT:02x}")),
            b'c' => self.continue_run(),
            b's' => self.step_run(),
            b'G' => self.write_gprs(body),
            b'g' => self.read_gprs(),
            b'H' | b'T' => self.send_text("OK"),
            b'M' => self.write_memory(body),
            b'm' => self.read_memory(body),
            b'P' => self.write_register(body),
            b'p' => self.read_register(body),
            b'Q' => self.process_q_write(body),
            b'q' => self.process_q_read(body),
            b'R' => self.restart(),
            b'V' => self.process_v_write(body),
            b'v' => self.process_v(body),
            b'X' => self.write_memory_binary(body),
            b'Z' => self.set_breakpoint(body),
            b'z' => self.clear_breakpoint(body),
            _ => self.error(GdbError::UnsupportedCommand),
        }
    }

    fn restart(&mut self) {
        self.core.reset();
        self.send_text("OK");
    }

    fn continue_run(&mut self) {
        self.is_paused = false;
        self.needs_callback = true;
    }

    fn step_run(&mut self) {
        let pc = self.core.cpu().gprs[15] as u32;
        self.core.step();
        let new_pc = self.core.cpu().gprs[15] as u32;
        if pc >= GBA_SIZE_BIOS && new_pc < GBA_SIZE_BIOS {
            let breakpoint = Breakpoint {
                address: pc,
                break_type: BreakpointType::Hardware,
                is_temporary: true,
                ..Breakpoint::default()
            };
            self.core.set_breakpoint(None, &breakpoint);
            self.continue_run();
            return;
        }
        self.send_text(&format!("S{SIGTRAP:02x}"));
    }

    fn write_memory_binary(&mut self, body: &[u8]) {
        let mut index = 0;
        let address = read_hex(body, &mut index);
        index += 1;
        let size = read_hex(body, &mut index) as usize;
        index += 1;
        if size > MAX_TRANSFER {
            self.error(GdbError::BadArguments);
            return;
        }

        for i in 0..size {
            let mut byte = body.get(index).copied().unwrap_or(0);
            index += 1;
            if byte == 0x7D {
                byte = body.get(index).copied().unwrap_or(0) ^ 0x20;
                index += 1;
            }
            self.core.write8(address.wrapping_add(i as u32), 0, byte);
        }
        self.send_text("OK");
    }

    fn write_memory(&mut self, body: &[u8]) {
        let mut index = 0;
        let address = read_hex(body, &mut index);
        index += 1;
        let size = read_hex(body, &mut index) as usize;
        index += 1;
        if size > MAX_TRANSFER {
            self.error(GdbError::BadArguments);
            return;
        }

        for i in 0..size {
            let byte = hex2int(body.get(index..).unwrap_or_default(), 2);
            index += 2;
            self.core
                .write8(address.wrapping_add(i as u32), 0, byte as u8);
        }
        self.send_text("OK");
    }

    fn read_memory(&mut self, body: &[u8]) {
        let mut index = 0;
        let address = read_hex(body, &mut index);
        index += 1;
        let size = read_hex(body, &mut index) as usize;
        if size > MAX_TRANSFER {
            self.error(GdbError::BadArguments);
            return;
        }

        let mut reply = Vec::with_capacity(size * 2);
        for i in 0..size {
            let byte = self.core.read8(address.wrapping_add(i as u32), 0);
            reply.push(hex_digit(byte >> 4));
            reply.push(hex_digit(byte & 0xF));
        }
        self.send_message(&reply);
    }

    fn write_gprs(&mut self, body: &[u8]) {
        let mut gprs = [0i32; 16];
        for (register, chunk) in body.chunks(8).take(16).enumerate() {
            gprs[register] = hex2int(chunk, 8) as i32;
        }
        self.core.cpu().gprs = gprs;
        self.core.cpu().write_pc();
        self.send_text("OK");
    }

    fn read_gprs(&mut self) {
        let cpu = self.core.cpu().clone();
        let mut reply = String::with_capacity(17 * 8);
        for value in &cpu.gprs[..15] {
            reply.push_str(&hex32_le(*value as u32));
        }
        reply.push_str(&hex32_le(cpu.read_pc()));
        reply.push_str(&hex32_le(cpu.cpsr));
        self.send_text(&reply);
    }

    fn write_register(&mut self, body: &[u8]) {
        let mut index = 0;
        let register = read_hex(body, &mut index);
        index += 1;
        let value = read_hex(body, &mut index).swap_bytes();

        if register <= 15 {
            self.core.cpu().gprs[register as usize] = value as i32;
            if register == 15 {
                self.core.cpu().write_pc();
            }
        } else if register == 0x19 {
            self.core.cpu().cpsr = value;
        } else {
            self.send_message(b"");
            return;
        }
        self.send_text("OK");
    }

    fn read_register(&mut self, body: &[u8]) {
        let mut index = 0;
        let register = read_hex(body, &mut index);
        let value = {
            let cpu = self.core.cpu();
            match register {
                0..=14 => Some(cpu.gprs[register as usize] as u32),
                15 => Some(cpu.read_pc()),
                0x19 => Some(cpu.cpsr),
                _ => None,
            }
        };
        match value {
            Some(value) => self.send_text(&hex32_le(value)),
            None => self.send_message(b""),
        }
    }

    fn process_q_supported(&mut self, body: &[u8]) {
        let terminator = body
            .iter()
            .rposition(|&byte| byte == b'#')
            .unwrap_or(body.len());
        self.supports_swbreak = false;
        self.supports_hwbreak = false;
        let mut position = 0;
        while position < terminator {
            let end = body[position..terminator]
                .iter()
                .position(|&byte| byte == b';')
                .map(|offset| position + offset);
            let length = end.unwrap_or(terminator) - position;
            let token = &body[position..position + length];
            if prefix_matches(token, b"swbreak+") {
                self.supports_swbreak = true;
            } else if prefix_matches(token, b"hwbreak+") {
                self.supports_hwbreak = true;
            } else if prefix_matches(token, b"swbreak-") {
                self.supports_swbreak = false;
            } else if prefix_matches(token, b"hwbreak-") {
                self.supports_hwbreak = false;
            }
            let Some(end) = end else {
                break;
            };
            position = end + 1;
        }
        self.send_text(
            "swbreak+;hwbreak+;qXfer:features:read+;qXfer:memory-map:read+;QStartNoAckMode+",
        );
    }

    fn process_qxfer(&mut self, params: &[u8], data: &[u8]) {
        let mut offset = 0u32;
        let mut index = 0;
        while index < params.len() && params[index] != b',' {
            offset = offset.wrapping_shl(4) | hex2int(&params[index..], 1);
            index += 1;
        }
        if index >= params.len() {
            self.error(GdbError::BadArguments);
            return;
        }

        index += 1;
        let mut length = 0u32;
        while index + 3 < params.len() {
            length = length.wrapping_shl(4) | hex2int(&params[index..], 1);
            index += 1;
        }
        length = length.wrapping_add(1);
        if length as usize + 4 > GDB_STUB_MAX_LINE {
            length = (GDB_STUB_MAX_LINE - 4) as u32;
        }

        let data_length = data.len();
        let offset_usize = offset as usize;
        if data_length < offset_usize {
            self.error(GdbError::BadArguments);
            return;
        }
        let (prefix, copy) = if data_length < length as usize + offset_usize {
            (b'l', data_length - offset_usize + 1)
        } else {
            (b'm', length as usize)
        };
        // strlcpy(dst, src, length) copies length - 1 characters.
        let take = copy.saturating_sub(1);
        let start = offset_usize.min(data_length);
        let end = start.saturating_add(take).min(data_length);
        let mut reply = Vec::with_capacity(1 + end - start);
        reply.push(prefix);
        reply.extend_from_slice(&data[start..end]);
        self.send_message(&reply);
    }

    fn generate_memory_map(&self) -> String {
        let mut xml = String::from("<memory-map version=\"1.0\">");
        for block in self.core.list_memory_blocks() {
            if block.flags & MEMORY_MAPPED == 0 {
                continue;
            }
            let kind = if block.flags & (MEMORY_WRITE | MEMORY_WORM) != 0 {
                "ram"
            } else {
                "rom"
            };
            xml.push_str(&format!(
                "<memory type=\"{kind}\" start=\"0x{:08x}\" length=\"0x{:08x}\"/>",
                block.start, block.size
            ));
            if xml.len() >= GDB_STUB_MAX_LINE {
                break;
            }
        }
        xml.push_str("</memory-map>");
        if xml.len() > GDB_STUB_MAX_LINE {
            xml.truncate(GDB_STUB_MAX_LINE);
        }
        xml
    }

    fn memory_map(&mut self) -> String {
        if self.memory_map_xml.is_empty() {
            self.memory_map_xml = self.generate_memory_map();
        }
        self.memory_map_xml.clone()
    }

    fn process_q_read(&mut self, body: &[u8]) {
        self.outgoing.clear();
        if body.starts_with(b"HostInfo#") {
            self.send_text(
                "cputype:12;cpusubtype:5:ostype:none;vendor:none;endian:little;ptrsize:4;",
            );
            return;
        }
        if body.starts_with(b"Attached#") {
            self.outgoing = b"1".to_vec();
        } else if body.starts_with(b"VAttachOrWaitSupported#") {
            self.outgoing = b"OK".to_vec();
        } else if body.starts_with(b"C#") {
            self.outgoing = b"QC1".to_vec();
        } else if body.starts_with(b"fThreadInfo#") {
            self.outgoing = b"m1".to_vec();
        } else if body.starts_with(b"sThreadInfo#") {
            self.outgoing = b"l".to_vec();
        } else if body.starts_with(b"Xfer:features:read:target.xml:") {
            self.process_qxfer(&body[30..], TARGET_XML);
            return;
        } else if body.starts_with(b"Xfer:memory-map:read::") {
            let xml = self.memory_map();
            self.process_qxfer(&body[22..], xml.as_bytes());
            return;
        } else if body.starts_with(b"Supported:") {
            self.process_q_supported(&body[10..]);
            return;
        }
        let outgoing = self.outgoing.clone();
        self.send_message(&outgoing);
    }

    fn process_q_write(&mut self, body: &[u8]) {
        self.outgoing.clear();
        if body.starts_with(b"StartNoAckMode#") {
            self.line_ack = GdbAckState::Off;
            self.outgoing = b"OK".to_vec();
        }
        let outgoing = self.outgoing.clone();
        self.send_message(&outgoing);
    }

    fn process_v_write(&mut self, _body: &[u8]) {
        self.send_message(b"");
    }

    fn process_v(&mut self, body: &[u8]) {
        if body.starts_with(b"Attach") {
            self.is_paused = true;
            if let Some(reply) = self.stop_reply(EntryReason::Manual, None) {
                // C's entered callback sends the stop reply and overwrites the
                // pending "1", so the caller sees the stop reply twice.
                self.send_message(&reply);
                self.send_message(&reply);
            }
            return;
        }
        if body.starts_with(b"Cont?") {
            self.send_text("vCont;c;s");
            return;
        }
        if body.starts_with(b"Cont") {
            self.process_vcont(&body[4..]);
            return;
        }
        if body.starts_with(b"File:") {
            self.process_vfile(&body[5..]);
            return;
        }
        self.send_message(b"");
    }

    fn process_vcont(&mut self, actions: &[u8]) {
        let mut action = None;
        for part in actions.split(|&byte| byte == b';') {
            if let Some(&first) = part.first() {
                action = Some(first);
                break;
            }
        }
        match action {
            Some(b'c' | b'C') => self.continue_run(),
            Some(b's' | b'S') => self.step_run(),
            _ => self.send_message(b""),
        }
    }

    fn process_vfile(&mut self, body: &[u8]) {
        if body.starts_with(b"setfs:") || body.starts_with(b"close:") {
            self.send_text("F0");
        } else if body.starts_with(b"open:") {
            // No filesystem is exposed; report ENOENT deterministically.
            self.send_text("F-1,2");
        } else if body.starts_with(b"unlink:") {
            self.send_text("F-1,2");
        } else if body.starts_with(b"pread:") || body.starts_with(b"pwrite:") {
            self.send_text("F-1,9");
        } else {
            self.send_message(b"");
        }
    }

    fn set_breakpoint(&mut self, body: &[u8]) {
        let Some(&kind) = body.first() else {
            self.send_message(b"");
            return;
        };
        let start = 2.min(body.len());
        let mut index = 0;
        let address = read_hex(&body[start..], &mut index);
        let breakpoint = Breakpoint {
            address,
            break_type: BreakpointType::Hardware,
            ..Breakpoint::default()
        };
        let mut watchpoint = Watchpoint {
            min_address: address,
            max_address: address.wrapping_add(1),
            ..Watchpoint::default()
        };

        match kind {
            b'0' | b'1' => {
                self.core.set_breakpoint(None, &breakpoint);
            }
            b'2' => {
                watchpoint.watch_type =
                    if self.watchpoints_behavior == GdbWatchpointsBehavior::OverrideLogicAnyWrite {
                        WatchpointType::Write
                    } else {
                        WatchpointType::WriteChange
                    };
                self.core.set_watchpoint(None, &watchpoint);
            }
            b'3' => {
                watchpoint.watch_type = WatchpointType::Read;
                self.core.set_watchpoint(None, &watchpoint);
            }
            b'4' => {
                watchpoint.watch_type = WatchpointType::ReadWrite;
                self.core.set_watchpoint(None, &watchpoint);
            }
            _ => {
                self.send_message(b"");
                return;
            }
        }
        self.send_text("OK");
    }

    fn clear_breakpoint(&mut self, body: &[u8]) {
        let Some(&kind) = body.first() else {
            self.send_text("OK");
            return;
        };
        let start = 2.min(body.len());
        let mut index = 0;
        let address = read_hex(&body[start..], &mut index);
        match kind {
            b'0' | b'1' => {
                let points = self.core.list_breakpoints();
                for point in points {
                    if point.address == address {
                        self.core.clear_breakpoint(point.id);
                    }
                }
            }
            b'2' | b'3' | b'4' => {
                let points = self.core.list_watchpoints();
                for point in points {
                    if address >= point.min_address && address < point.max_address {
                        self.core.clear_breakpoint(point.id);
                    }
                }
            }
            _ => {}
        }
        self.send_text("OK");
    }
}

fn hex_digit(value: u8) -> u8 {
    match value & 0xF {
        digit @ 0..=9 => b'0' + digit,
        digit => b'a' + digit - 10,
    }
}

fn hex2int(bytes: &[u8], max_digits: usize) -> u32 {
    let mut value = 0u32;
    for &byte in bytes.iter().take(max_digits) {
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            _ => break,
        };
        value = value.wrapping_mul(16).wrapping_add(u32::from(digit));
    }
    value
}

fn prefix_matches(token: &[u8], literal: &[u8]) -> bool {
    token.len() <= literal.len() && literal.starts_with(token)
}

fn read_hex(bytes: &[u8], index: &mut usize) -> u32 {
    let start = *index;
    let mut scan = 0;
    while scan < 8 && start + scan < bytes.len() {
        let byte = bytes[start + scan];
        if byte == b',' || byte == b':' || byte == b'=' {
            break;
        }
        scan += 1;
    }
    *index = start + scan;
    hex2int(&bytes[start..start + scan], scan)
}

fn hex32_le(value: u32) -> String {
    let bytes = value.to_le_bytes();
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3]
    )
}

impl<C: DebuggerCore> std::fmt::Debug for GdbStub<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GdbStub")
            .field("listening", &self.listener.is_some())
            .field("connected", &self.connection.is_some())
            .field("outgoing", &String::from_utf8_lossy(&self.outgoing))
            .field("line_ack", &self.line_ack)
            .field("paused", &self.is_paused)
            .finish_non_exhaustive()
    }
}
