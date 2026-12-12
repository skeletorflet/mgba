#![allow(clippy::arc_with_non_send_sync)]
mod support;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

use gba_sio::SioDriver;
use sio_drivers::gba_dolphin::{self, Dolphin, State};
use support::*;

struct NetState {
    data_port: u16,
    clock_port: u16,
    data: Option<TcpStream>,
    clock: Option<TcpStream>,
    event_at: Option<i32>,
    time: i32,
    io: [u16; 0x100],
    irqs: u32,
}

impl Default for NetState {
    fn default() -> Self {
        Self {
            data_port: 0,
            clock_port: 0,
            data: None,
            clock: None,
            event_at: None,
            time: 0,
            io: [0; 0x100],
            irqs: 0,
        }
    }
}

struct NetworkHost {
    state: std::sync::Arc<std::sync::Mutex<NetState>>,
}

fn lock(state: &std::sync::Arc<std::sync::Mutex<NetState>>) -> std::sync::MutexGuard<'_, NetState> {
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl NetworkHost {
    fn new(state: std::sync::Arc<std::sync::Mutex<NetState>>) -> Self {
        Self { state }
    }
}

impl gba_dolphin::Host for NetworkHost {
    fn connect(&mut self, _data_port: u16, _clock_port: u16) -> bool {
        let mut state = lock(&self.state);
        let data = TcpStream::connect(("127.0.0.1", state.data_port)).ok();
        let clock = TcpStream::connect(("127.0.0.1", state.clock_port)).ok();
        let (Some(data), Some(clock)) = (data, clock) else {
            return false;
        };
        let _ = data.set_nonblocking(true);
        let _ = clock.set_nonblocking(true);
        state.data = Some(data);
        state.clock = Some(clock);
        true
    }

    fn is_connected(&self) -> bool {
        lock(&self.state).data.is_some()
    }

    fn schedule_event(&mut self, delay: i32) {
        let mut state = lock(&self.state);
        state.event_at = Some(state.time.wrapping_add(delay));
    }

    fn deschedule_event(&mut self) {
        lock(&self.state).event_at = None;
    }

    fn poll_clock(&mut self) {}

    fn poll_data(&mut self) {}

    fn recv_clock(&mut self, buffer: &mut [u8]) -> usize {
        let mut state = lock(&self.state);
        match state.clock.as_mut().map(|stream| stream.read(buffer)) {
            Some(Ok(n)) => n,
            _ => 0,
        }
    }

    fn recv_data(&mut self, buffer: &mut [u8]) -> usize {
        let mut state = lock(&self.state);
        match state.data.as_mut().map(|stream| stream.read(buffer)) {
            Some(Ok(n)) => n,
            _ => 0,
        }
    }

    fn send_data(&mut self, buffer: &[u8]) -> usize {
        let mut state = lock(&self.state);
        match state.data.as_mut().map(|stream| stream.write(buffer)) {
            Some(Ok(n)) => n,
            _ => 0,
        }
    }

    fn joy_send(&mut self, command: u8, data: &mut [u8; 5]) -> usize {
        let mut state = lock(&self.state);
        let stat = 0x158 >> 1;
        let cnt = 0x140 >> 1;
        match command {
            0xFF | 0x00 => {
                if command == 0xFF {
                    state.io[cnt] |= 0x0001;
                }
                if state.io[cnt] & 0x0040 != 0 {
                    state.irqs += 1;
                }
                data[0] = 0x00;
                data[1] = 0x04;
                data[2] = state.io[stat] as u8;
                3
            }
            0x15 => {
                state.io[cnt] |= 0x0002;
                state.io[stat] |= 0x0002;
                state.io[0x150 >> 1] = u16::from(data[0]) | (u16::from(data[1]) << 8);
                state.io[0x152 >> 1] = u16::from(data[2]) | (u16::from(data[3]) << 8);
                data[0] = state.io[stat] as u8;
                if state.io[cnt] & 0x0040 != 0 {
                    state.irqs += 1;
                }
                1
            }
            0x14 => {
                let lo = state.io[0x154 >> 1];
                let hi = state.io[0x156 >> 1];
                data[0] = lo as u8;
                data[1] = (lo >> 8) as u8;
                data[2] = hi as u8;
                data[3] = (hi >> 8) as u8;
                data[4] = state.io[stat] as u8;
                state.io[cnt] |= 0x0004;
                state.io[stat] &= !0x0008;
                if state.io[cnt] & 0x0040 != 0 {
                    state.irqs += 1;
                }
                5
            }
            _ => 0,
        }
    }
}

fn listeners() -> (TcpListener, TcpListener) {
    (
        TcpListener::bind(("127.0.0.1", 0)).unwrap(),
        TcpListener::bind(("127.0.0.1", 0)).unwrap(),
    )
}

fn ports(listener: &(TcpListener, TcpListener)) -> (u16, u16) {
    (
        listener.0.local_addr().unwrap().port(),
        listener.1.local_addr().unwrap().port(),
    )
}

struct Fixture {
    oracle: *mut std::ffi::c_void,
    dolphin: Dolphin,
    net: std::sync::Arc<std::sync::Mutex<NetState>>,
    c_data: TcpStream,
    c_clock: TcpStream,
    r_data: TcpStream,
    r_clock: TcpStream,
}

impl Fixture {
    fn new() -> Self {
        let c_listeners = listeners();
        let r_listeners = listeners();
        let (c_data_port, c_clock_port) = ports(&c_listeners);
        let (r_data_port, r_clock_port) = ports(&r_listeners);
        let net = std::sync::Arc::new(std::sync::Mutex::new(NetState {
            data_port: r_data_port,
            clock_port: r_clock_port,
            ..NetState::default()
        }));
        let mut dolphin = Dolphin::new(Box::new(NetworkHost::new(std::sync::Arc::clone(&net))));
        assert!(dolphin.connect(r_data_port, r_clock_port));
        let r_data = r_listeners.0.accept().unwrap().0;
        let r_clock = r_listeners.1.accept().unwrap().0;
        r_data.set_nonblocking(true).unwrap();
        r_clock.set_nonblocking(true).unwrap();
        unsafe {
            let oracle = oracle_dolphin_new();
            assert_ne!(
                oracle_dolphin_connect(oracle, i32::from(c_data_port), i32::from(c_clock_port)),
                0
            );
            let c_data = c_listeners.0.accept().unwrap().0;
            let c_clock = c_listeners.1.accept().unwrap().0;
            c_data.set_nonblocking(true).unwrap();
            c_clock.set_nonblocking(true).unwrap();
            Self {
                oracle,
                dolphin,
                net,
                c_data,
                c_clock,
                r_data,
                r_clock,
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_dolphin_free(self.oracle) };
    }
}

impl Fixture {
    fn send_clock(&mut self, slice: i32) {
        self.c_clock.write_all(&slice.to_be_bytes()).unwrap();
        self.r_clock.write_all(&slice.to_be_bytes()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    fn send_command(&mut self, bytes: &[u8]) {
        self.c_data.write_all(bytes).unwrap();
        self.r_data.write_all(bytes).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    fn run(&mut self) {
        unsafe { oracle_dolphin_run(self.oracle, 0) };
        self.dolphin.run_event(0);
    }

    fn host_io(&self, address: u16) -> u16 {
        lock(&self.net).io[(address >> 1) as usize]
    }

    fn read_reply(&mut self, expected: usize) -> (Vec<u8>, Vec<u8>) {
        let mut c = vec![0u8; expected];
        let mut r = vec![0u8; expected];
        let mut c_got = 0;
        let mut r_got = 0;
        for _ in 0..50 {
            if c_got < expected
                && let Ok(n) = self.c_data.read(&mut c[c_got..])
            {
                c_got += n;
            }
            if r_got < expected
                && let Ok(n) = self.r_data.read(&mut r[r_got..])
            {
                r_got += n;
            }
            if c_got >= expected && r_got >= expected {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(c_got, expected, "C reply short");
        assert_eq!(r_got, expected, "Rust reply short");
        (c, r)
    }
}

#[test]
fn dolphin_handshake_bytes_match() {
    let mut fixture = Fixture::new();
    unsafe {
        // The driver's event was scheduled by init; reset it to the wait-for-first-clock state.
        oracle_dolphin_reset(fixture.oracle);
        fixture.dolphin.reset();
        oracle_dolphin_set_mode(fixture.oracle, JOYBUS.bits() as i32);
        fixture.dolphin.set_mode(JOYBUS);
        assert!(fixture.dolphin.active());

        for (index, (command, payload, reply_len)) in [
            (0u8, &[][..], 3usize),
            (0xFFu8, &[][..], 3),
            (0x15u8, &[0x11u8, 0x22, 0x33, 0x44][..], 1),
            (0x14u8, &[][..], 5),
            (0x99u8, &[][..], 0),
        ]
        .into_iter()
        .enumerate()
        {
            // Same machine state on both sides.
            fixture.send_clock(4096);
            let mut bytes = vec![command];
            bytes.extend_from_slice(payload);
            fixture.send_command(&bytes);
            fixture.run();
            let (c_reply, r_reply) = fixture.read_reply(reply_len);
            assert_eq!(c_reply, r_reply, "reply {index}");
            assert_eq!(
                oracle_dolphin_state(fixture.oracle),
                match fixture.dolphin.state() {
                    State::WaitForFirstClock => 0,
                    State::WaitForClock => 1,
                    State::WaitForCommand => 2,
                },
                "state {index}"
            );
            assert_eq!(oracle_dolphin_clock_slice(fixture.oracle), fixture.dolphin.clock_slice(), "slice {index}");
            assert_eq!(oracle_dolphin_active(fixture.oracle) != 0, fixture.dolphin.active());
            for address in [0x140u16, 0x150, 0x152, 0x154, 0x156, 0x158] {
                assert_eq!(
                    oracle_dolphin_io(fixture.oracle, i32::from(address)) as u16,
                    fixture.host_io(address),
                    "io {address:03X} at {index}"
                );
            }
        }

        // Clock without a command: both wait, reschedule and time out the same way.
        fixture.send_clock(4096);
        fixture.run();
        assert_eq!(oracle_dolphin_state(fixture.oracle), 2);
        assert_eq!(fixture.dolphin.state(), State::WaitForCommand);
        assert_eq!(
            oracle_dolphin_clock_slice(fixture.oracle),
            fixture.dolphin.clock_slice()
        );
        // The queued command is then processed without another clock slice.
        fixture.send_command(&[0x00]);
        fixture.run();
        let (c_reply, r_reply) = fixture.read_reply(3);
        assert_eq!(c_reply, r_reply);
    }
}
