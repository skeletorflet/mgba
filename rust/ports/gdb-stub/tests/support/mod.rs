//! Shared test support: a deterministic fake core and socket helpers.

#![allow(dead_code)]

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use gdb_stub::{
    ArmCpu, Breakpoint, DebuggerCore, GdbStub, MEMORY_MAPPED, MEMORY_READ, MEMORY_WRITE,
    MemoryBlock, Watchpoint,
};

/// Fake RAM size.
pub const RAM_SIZE: usize = 0x10000;

static TEST_LOCK: Mutex<()> = Mutex::new(());

/// Serialize tests that reserve loopback ports.
pub fn test_lock() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

/// Deterministic fake core matching `tests/support/oracle.c`.
pub struct FakeCore {
    /// Register file.
    pub cpu: ArmCpu,
    /// 64 KiB of RAM at address 0.
    pub ram: Vec<u8>,
    /// Reported memory blocks.
    pub blocks: Vec<MemoryBlock>,
    /// Stored breakpoints.
    pub breakpoints: Vec<Breakpoint>,
    /// Stored watchpoints.
    pub watchpoints: Vec<Watchpoint>,
    /// Jump into the BIOS when stepping from 0x4000 (Rust-only test hook).
    pub jump_into_bios: bool,
    /// Number of resets requested through the core trait.
    pub resets: u32,
    next_id: i64,
}

impl FakeCore {
    /// New core with the shared RAM pattern.
    #[must_use]
    pub fn new() -> Self {
        let mut ram = vec![0u8; RAM_SIZE];
        for (index, byte) in ram.iter_mut().enumerate() {
            *byte = (index as u32 * 7 + 3) as u8;
        }
        Self {
            cpu: ArmCpu::new(),
            ram,
            blocks: vec![MemoryBlock {
                id: 0,
                start: 0,
                end: RAM_SIZE as u32,
                size: RAM_SIZE as u32,
                flags: MEMORY_READ | MEMORY_WRITE | MEMORY_MAPPED,
            }],
            breakpoints: Vec::new(),
            watchpoints: Vec::new(),
            jump_into_bios: false,
            resets: 0,
            next_id: 1,
        }
    }

    /// Number of breakpoints.
    #[must_use]
    pub fn breakpoint_count(&self) -> usize {
        self.breakpoints.len()
    }

    /// Number of watchpoints.
    #[must_use]
    pub fn watchpoint_count(&self) -> usize {
        self.watchpoints.len()
    }
}

impl Default for FakeCore {
    fn default() -> Self {
        Self::new()
    }
}

impl DebuggerCore for FakeCore {
    fn cpu(&mut self) -> &mut ArmCpu {
        &mut self.cpu
    }

    fn step(&mut self) {
        if self.jump_into_bios && self.cpu.gprs[15] == 0x4000 {
            self.cpu.gprs[15] = 0;
            return;
        }
        let step = if self.cpu.thumb() { 2 } else { 4 };
        self.cpu.gprs[15] += step;
    }

    fn reset(&mut self) {
        self.resets += 1;
    }

    fn frame_counter(&self) -> u32 {
        0
    }

    fn read8(&mut self, address: u32, _segment: i32) -> u8 {
        self.ram[address as usize & (RAM_SIZE - 1)]
    }

    fn write8(&mut self, address: u32, _segment: i32, value: u8) {
        self.ram[address as usize & (RAM_SIZE - 1)] = value;
    }

    fn list_memory_blocks(&self) -> Vec<MemoryBlock> {
        self.blocks.clone()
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
        if let Some(position) = self.breakpoints.iter().position(|point| point.id == id) {
            self.breakpoints.remove(position);
            return true;
        }
        if let Some(position) = self.watchpoints.iter().position(|point| point.id == id) {
            self.watchpoints.remove(position);
            return true;
        }
        false
    }
}

/// Frame a textual payload as a GDB packet.
#[must_use]
pub fn frame(payload: &[u8]) -> Vec<u8> {
    let mut sum = 0u8;
    for &byte in payload {
        sum = sum.wrapping_add(byte);
    }
    let mut packet = Vec::with_capacity(payload.len() + 4);
    packet.push(b'$');
    packet.extend_from_slice(payload);
    packet.push(b'#');
    packet.push(hex_digit(sum >> 4));
    packet.push(hex_digit(sum & 0xF));
    packet
}

/// Little-endian 32-bit hex, the representation used by `g`.
#[must_use]
pub fn hex32_le(value: u32) -> String {
    let bytes = value.to_le_bytes();
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3]
    )
}

fn hex_digit(value: u8) -> u8 {
    match value & 0xF {
        digit @ 0..=9 => b'0' + digit,
        digit => b'a' + digit - 10,
    }
}

/// Find an unused loopback port.
#[must_use]
pub fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("local address").port()
}

/// Connect a client to a stub and configure short reads.
#[must_use]
pub fn connect(port: u16) -> TcpStream {
    let stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to stub");
    stream
        .set_read_timeout(Some(Duration::from_millis(50)))
        .expect("set timeout");
    stream.set_nodelay(true).expect("nodelay");
    stream
}

/// Read one framed packet, skipping protocol acks.
#[must_use]
pub fn try_read_packet(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut packet = Vec::new();
    let mut in_packet = false;
    loop {
        let mut byte = [0u8; 1];
        match stream.read(&mut byte) {
            Ok(0) => panic!("stub closed the connection"),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => return None,
            Err(error) if error.kind() == ErrorKind::TimedOut => return None,
            Err(error) => panic!("socket read failed: {error}"),
        }
        match byte[0] {
            b'+' | b'-' if !in_packet => continue,
            b'$' if !in_packet => {
                in_packet = true;
                packet.push(byte[0]);
            }
            _ if in_packet => {
                packet.push(byte[0]);
                if packet.len() >= 4 && packet[packet.len() - 3] == b'#' {
                    return Some(packet);
                }
            }
            _ => panic!("unexpected byte {:#04x} outside a packet", byte[0]),
        }
    }
}

/// Drive a Rust stub until it replies to a packet already written.
#[must_use]
pub fn exchange_rust<C: DebuggerCore>(
    stub: &mut GdbStub<C>,
    client: &mut TcpStream,
    packet: &[u8],
) -> Vec<u8> {
    client.write_all(packet).expect("write packet");
    for _ in 0..2000 {
        stub.update(0);
        if let Some(reply) = try_read_packet(client) {
            return reply;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    panic!("stub did not reply");
}
