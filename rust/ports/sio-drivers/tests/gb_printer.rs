#![allow(clippy::arc_with_non_send_sync)]
mod support;

use gb_peripherals::sio::{SioDriver, SioHost};
use sio_drivers::gb_printer::{
    COMMAND_DATA, COMMAND_INIT, COMMAND_PRINT, Printer, STATUS_PRINTING, STATUS_PRINT_REQ,
    STATUS_READY,
};
use support::*;

struct DummyHost;

impl SioHost for DummyHost {
    fn double_speed(&self) -> u32 {
        0
    }
    fn cycle_delta(&self) -> i32 {
        0
    }
    fn read_io(&self, _register: u8) -> u8 {
        0
    }
    fn write_io(&mut self, _register: u8, _value: u8) {}
    fn update_irqs(&mut self) {}
}

type Prints = std::rc::Rc<std::cell::RefCell<Vec<(usize, Vec<u8>)>>>;

struct Fixture {
    oracle: *mut std::ffi::c_void,
    printer: Printer,
    pending: u8,
    prints: Prints,
}

impl Fixture {
    fn new() -> Self {
        let prints = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut printer = Printer::new();
        let sink = std::rc::Rc::clone(&prints);
        printer.set_print_callback(Some(Box::new(move |height, data| {
            sink.borrow_mut().push((height, data.to_vec()));
        })));
        Self {
            oracle: unsafe { oracle_printer_new() },
            printer,
            pending: 0xFF,
            prints,
        }
    }

    fn write(&mut self, sb: u8, sc: u8) {
        let c_pending = unsafe { oracle_printer_write(self.oracle, i32::from(sb), i32::from(sc)) };
        let mut host = DummyHost;
        self.printer.write_sb(&mut host, sb);
        self.printer.write_sc(&mut host, sc);
        if let Some(pending) = self.printer.take_pending_sb() {
            self.pending = pending;
        }
        assert_eq!(c_pending as u8, self.pending, "pending after {sb:02X}/{sc:02X}");
        unsafe {
            assert_eq!(oracle_printer_status(self.oracle) as u8, self.printer.status);
            assert_eq!(oracle_printer_checksum(self.oracle) as u16, self.printer.checksum);
            assert_eq!(oracle_printer_command(self.oracle) as u8, self.printer.command);
            assert_eq!(oracle_printer_next(self.oracle) as u8, self.printer.next as u8);
            assert_eq!(oracle_printer_index(self.oracle) as usize, self.printer.current_index);
            assert_eq!(oracle_printer_remaining(self.oracle) as u16, self.printer.remaining_bytes);
            assert_eq!(oracle_printer_compression(self.oracle) != 0, self.printer.compression);
            assert_eq!(oracle_printer_byte(self.oracle) as u8, self.printer.byte);
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_printer_free(self.oracle) };
    }
}

fn packet(fixture: &mut Fixture, command: u8, data: &[u8]) {
    fixture.write(0x88, 0x81);
    fixture.write(0x33, 0x81);
    fixture.write(command, 0x81);
    fixture.write(0x00, 0x81); // no compression
    fixture.write(data.len() as u8, 0x81);
    fixture.write((data.len() >> 8) as u8, 0x81);
    let mut checksum = command ^ (data.len() as u8) ^ ((data.len() >> 8) as u8);
    for byte in data {
        fixture.write(*byte, 0x81);
        checksum ^= byte;
    }
    fixture.write(checksum, 0x81);
    fixture.write(0x00, 0x81);
    fixture.write(0x00, 0x81); // keepalive
    fixture.write(0x00, 0x81); // status
}

#[test]
fn printer_commands_and_print_match() {
    let mut fixture = Fixture::new();
    // INIT resets status and index.
    packet(&mut fixture, COMMAND_INIT, &[]);
    // 640 bytes of DATA reach the READY threshold.
    let data: Vec<u8> = (0..640).map(|i| i as u8).collect();
    packet(&mut fixture, COMMAND_DATA, &data);
    assert_eq!(unsafe { oracle_printer_status(fixture.oracle) } as u8 & STATUS_READY, STATUS_READY);
    assert_eq!(fixture.printer.status & STATUS_READY, STATUS_READY);

    // PRINT with the accumulated 640 bytes triggers the print callback.
    packet(&mut fixture, COMMAND_PRINT, &[]);
    assert_eq!(unsafe { oracle_printer_print_count(fixture.oracle) }, 1);
    let prints = fixture.prints.borrow();
    assert_eq!(prints.len(), 1);
    assert_eq!(prints[0].0, 16);
    unsafe {
        assert_eq!(oracle_printer_print_height(fixture.oracle), 16);
        let c_data = std::slice::from_raw_parts(
            oracle_printer_print_data(fixture.oracle),
            160 * 144 / 2,
        );
        // Only the bytes filled by the DATA command are defined in C (the rest of the malloc'd
        // printer buffer is untouched).
        assert_eq!(prints[0].1[..640], c_data[..640]);
        assert_eq!(fixture.printer.status & (STATUS_PRINTING | STATUS_PRINT_REQ), STATUS_PRINTING | STATUS_PRINT_REQ);
    }
    fixture.printer.done_printing();
    unsafe { oracle_printer_done(fixture.oracle) };
    assert_eq!(
        unsafe { oracle_printer_status(fixture.oracle) } as u8,
        fixture.printer.status
    );
}

#[test]
fn printer_random_bytes_match() {
    let mut fixture = Fixture::new();
    let mut seed = 0xDEAD_BEEFu32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed
    };
    for _ in 0..2000 {
        let sb = (next() & 0xFF) as u8;
        let sc = match next() % 4 {
            0 => 0x81,
            1 => 0x80,
            2 => 0x01,
            _ => (next() & 0xFF) as u8,
        };
        fixture.write(sb, sc);
    }
}
