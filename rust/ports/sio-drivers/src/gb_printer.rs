//! Rust port of `src/gb/sio/printer.c`.
//!
//! The Game Boy Printer driver is a pure protocol state machine: SB carries packet bytes and
//! SC's start/clock bits advance the packet. Responses are placed in the serial unit's
//! `pendingSB` (the Rust [`gb_peripherals::sio::SioDriver::take_pending_sb`] hook). When a print
//! command completes, the packed bitmap is converted to one byte per pixel and handed to the
//! optional print callback.

use gb_peripherals::sio::{SioDriver, SioHost};

/// `GB_VIDEO_HORIZONTAL_PIXELS`.
pub const GB_VIDEO_HORIZONTAL_PIXELS: usize = 160;
/// `GB_VIDEO_VERTICAL_PIXELS`.
pub const GB_VIDEO_VERTICAL_PIXELS: usize = 144;
/// Size of the printer's bitmap (`horizontal * vertical / 2`).
pub const BUFFER_SIZE: usize = GB_VIDEO_HORIZONTAL_PIXELS * GB_VIDEO_VERTICAL_PIXELS / 2;

/// `GB_PRINTER_COMMAND_INIT`.
pub const COMMAND_INIT: u8 = 0x1;
/// `GB_PRINTER_COMMAND_PRINT`.
pub const COMMAND_PRINT: u8 = 0x2;
/// `GB_PRINTER_COMMAND_DATA`.
pub const COMMAND_DATA: u8 = 0x4;
/// `GB_PRINTER_COMMAND_STATUS`.
pub const COMMAND_STATUS: u8 = 0xF;

/// `GB_PRINTER_STATUS_CHECKSUM_ERROR`.
pub const STATUS_CHECKSUM_ERROR: u8 = 0x01;
/// `GB_PRINTER_STATUS_PRINTING`.
pub const STATUS_PRINTING: u8 = 0x02;
/// `GB_PRINTER_STATUS_PRINT_REQ`.
pub const STATUS_PRINT_REQ: u8 = 0x04;
/// `GB_PRINTER_STATUS_READY`.
pub const STATUS_READY: u8 = 0x08;
/// `GB_PRINTER_STATUS_LOW_BATTERY`.
pub const STATUS_LOW_BATTERY: u8 = 0x10;
/// `GB_PRINTER_STATUS_TIMEOUT`.
pub const STATUS_TIMEOUT: u8 = 0x20;
/// `GB_PRINTER_STATUS_PAPER_JAM`.
pub const STATUS_PAPER_JAM: u8 = 0x40;
/// `GB_PRINTER_STATUS_TEMPERATURE_ISSUE`.
pub const STATUS_TEMPERATURE_ISSUE: u8 = 0x80;

/// `enum GBPrinterPacketByte`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketByte {
    /// `GB_PRINTER_BYTE_MAGIC_0`.
    Magic0 = 0,
    /// `GB_PRINTER_BYTE_MAGIC_1`.
    Magic1,
    /// `GB_PRINTER_BYTE_COMMAND`.
    Command,
    /// `GB_PRINTER_BYTE_COMPRESSION`.
    Compression,
    /// `GB_PRINTER_BYTE_LENGTH_0`.
    Length0,
    /// `GB_PRINTER_BYTE_LENGTH_1`.
    Length1,
    /// `GB_PRINTER_BYTE_DATA`.
    Data,
    /// `GB_PRINTER_BYTE_CHECKSUM_0`.
    Checksum0,
    /// `GB_PRINTER_BYTE_CHECKSUM_1`.
    Checksum1,
    /// `GB_PRINTER_BYTE_KEEPALIVE`.
    Keepalive,
    /// `GB_PRINTER_BYTE_STATUS`.
    Status,
    /// `GB_PRINTER_BYTE_COMPRESSED_DATUM`.
    CompressedDatum,
    /// `GB_PRINTER_BYTE_UNCOMPRESSED_DATA`.
    UncompressedData,
}

/// Callback for a completed print: `print(printer, height, data)`.
pub type PrintCallback = Box<dyn FnMut(usize, &[u8])>;

/// `struct GBPrinter`.
pub struct Printer {
    /// `buffer`, the packed bitmap.
    pub buffer: Vec<u8>,
    /// `checksum`.
    pub checksum: u16,
    /// `command`.
    pub command: u8,
    /// `remainingBytes`.
    pub remaining_bytes: u16,
    /// `remainingCmpBytes`.
    pub remaining_cmp_bytes: u8,
    /// `currentIndex`.
    pub current_index: usize,
    /// `compression`.
    pub compression: bool,
    /// `byte`.
    pub byte: u8,
    /// `next`.
    pub next: PacketByte,
    /// `status`.
    pub status: u8,
    /// `printWait`.
    pub print_wait: i32,
    print: Option<PrintCallback>,
    pending_sb: Option<u8>,
}

impl Default for Printer {
    fn default() -> Self {
        Self::new()
    }
}

impl Printer {
    /// `GBPrinterCreate` followed by `GBPrinterInit`.
    #[must_use]
    pub fn new() -> Self {
        let mut printer = Self {
            buffer: Vec::new(),
            checksum: 0,
            command: 0,
            remaining_bytes: 0,
            remaining_cmp_bytes: 0,
            current_index: 0,
            compression: false,
            byte: 0,
            next: PacketByte::Magic0,
            status: 0,
            print_wait: -1,
            print: None,
            pending_sb: None,
        };
        printer.init();
        printer
    }

    /// Installs the `print` callback.
    pub fn set_print_callback(&mut self, callback: Option<PrintCallback>) {
        self.print = callback;
    }

    /// `GBPrinterInit`.
    pub fn init(&mut self) {
        self.checksum = 0;
        self.command = 0;
        self.remaining_bytes = 0;
        self.current_index = 0;
        self.compression = false;
        self.byte = 0;
        self.next = PacketByte::Magic0;
        self.status = 0;
        self.print_wait = -1;
        self.buffer = vec![0; BUFFER_SIZE];
    }

    /// `GBPrinterDeinit`.
    pub fn deinit(&mut self) {
        self.buffer.clear();
    }

    /// `GBPrinterDonePrinting`.
    pub fn done_printing(&mut self) {
        self.status &= !(STATUS_PRINTING | STATUS_PRINT_REQ);
    }

    fn process_byte(&mut self) {
        // `GB_PRINTER_COMMAND_PRINT` is a TODO in C.
        if self.command == COMMAND_DATA && self.current_index < BUFFER_SIZE {
            self.buffer[self.current_index] = self.byte;
            self.current_index += 1;
        }
    }

    fn write_sc_inner(&mut self, sc: u8) -> u8 {
        if sc & 0x81 != 0x81 {
            return sc;
        }
        self.pending_sb = Some(0);
        match self.next {
            PacketByte::Magic0 => {
                self.next = if self.byte == 0x88 {
                    PacketByte::Magic1
                } else {
                    PacketByte::Magic0
                };
            }
            PacketByte::Magic1 => {
                self.next = if self.byte == 0x33 {
                    PacketByte::Command
                } else {
                    PacketByte::Magic0
                };
            }
            PacketByte::Command => {
                self.checksum = u16::from(self.byte);
                self.command = self.byte;
                self.next = PacketByte::Compression;
            }
            PacketByte::Compression => {
                self.checksum = self.checksum.wrapping_add(u16::from(self.byte));
                self.compression = self.byte != 0;
                self.next = PacketByte::Length0;
            }
            PacketByte::Length0 => {
                self.checksum = self.checksum.wrapping_add(u16::from(self.byte));
                self.remaining_bytes = u16::from(self.byte);
                self.next = PacketByte::Length1;
            }
            PacketByte::Length1 => {
                self.checksum = self
                    .checksum
                    .wrapping_add(u16::from(self.byte));
                self.remaining_bytes |= u16::from(self.byte) << 8;
                self.next = if self.remaining_bytes != 0 {
                    PacketByte::Data
                } else {
                    PacketByte::Checksum0
                };
                if self.command == COMMAND_INIT {
                    self.current_index = 0;
                    self.status &= !(STATUS_PRINT_REQ | STATUS_READY);
                }
            }
            PacketByte::Data => {
                self.checksum = self.checksum.wrapping_add(u16::from(self.byte));
                if !self.compression {
                    self.process_byte();
                } else {
                    self.next = if self.byte & 0x80 != 0 {
                        PacketByte::CompressedDatum
                    } else {
                        PacketByte::UncompressedData
                    };
                    self.remaining_cmp_bytes = (self.byte & 0x7F) + 1;
                    if self.byte & 0x80 != 0 {
                        self.remaining_cmp_bytes = self.remaining_cmp_bytes.wrapping_add(1);
                    }
                }
                self.remaining_bytes = self.remaining_bytes.wrapping_sub(1);
                if self.remaining_bytes == 0 {
                    self.next = PacketByte::Checksum0;
                }
            }
            PacketByte::UncompressedData => {
                self.checksum = self.checksum.wrapping_add(u16::from(self.byte));
                self.process_byte();
                self.remaining_cmp_bytes = self.remaining_cmp_bytes.wrapping_sub(1);
                if self.remaining_cmp_bytes == 0 {
                    self.next = PacketByte::Data;
                }
                self.remaining_bytes = self.remaining_bytes.wrapping_sub(1);
                if self.remaining_bytes == 0 {
                    self.next = PacketByte::Checksum0;
                }
            }
            PacketByte::CompressedDatum => {
                self.checksum = self.checksum.wrapping_add(u16::from(self.byte));
                while self.remaining_cmp_bytes != 0 {
                    self.process_byte();
                    self.remaining_cmp_bytes = self.remaining_cmp_bytes.wrapping_sub(1);
                }
                self.remaining_bytes = self.remaining_bytes.wrapping_sub(1);
                if self.remaining_bytes == 0 {
                    self.next = PacketByte::Checksum0;
                } else {
                    self.next = PacketByte::Data;
                }
            }
            PacketByte::Checksum0 => {
                self.checksum ^= u16::from(self.byte);
                self.next = PacketByte::Checksum1;
            }
            PacketByte::Checksum1 => {
                self.checksum ^= u16::from(self.byte) << 8;
                self.next = PacketByte::Keepalive;
            }
            PacketByte::Keepalive => {
                self.pending_sb = Some(0x81);
                self.next = PacketByte::Status;
            }
            PacketByte::Status => {
                match self.command {
                    COMMAND_DATA => {
                        if self.current_index >= 0x280
                            && self.status & STATUS_CHECKSUM_ERROR == 0
                        {
                            self.status |= STATUS_READY;
                        }
                    }
                    COMMAND_PRINT if self.current_index >= GB_VIDEO_HORIZONTAL_PIXELS * 2 => {
                        self.print_wait = 0;
                    }
                    _ => {}
                }

                self.pending_sb = Some(self.status);
                self.next = PacketByte::Magic0;
            }
        }

        if self.print_wait == 0 {
            self.status &= !STATUS_READY;
            self.status |= STATUS_PRINTING | STATUS_PRINT_REQ;
            if let Some(print) = self.print.as_mut() {
                let lines = self.current_index / (2 * GB_VIDEO_HORIZONTAL_PIXELS);
                for y in 0..lines {
                    let mut line_buffer = [0u8; GB_VIDEO_HORIZONTAL_PIXELS * 2];
                    let buffer = &self.buffer[line_buffer.len() * y
                        ..line_buffer.len() * y + line_buffer.len()];
                    let mut i = 0;
                    while i < line_buffer.len() {
                        let ilo = buffer[i];
                        let ihi = buffer[i + 1];
                        let mut olo = 0u8;
                        let mut ohi = 0u8;
                        olo |= ihi & 0x80 | (ilo & 0x80) >> 1;
                        olo |= (ihi & 0x40) >> 1 | (ilo & 0x40) >> 2;
                        olo |= (ihi & 0x20) >> 2 | (ilo & 0x20) >> 3;
                        olo |= (ihi & 0x10) >> 3 | (ilo & 0x10) >> 4;
                        ohi |= (ihi & 0x08) << 4 | (ilo & 0x08) << 3;
                        ohi |= (ihi & 0x04) << 3 | (ilo & 0x04) << 2;
                        ohi |= (ihi & 0x02) << 2 | (ilo & 0x02) << 1;
                        ohi |= (ihi & 0x01) << 1 | (ilo & 0x01);
                        line_buffer[((i >> 1) & 0x7) * GB_VIDEO_HORIZONTAL_PIXELS / 4
                            + ((i >> 3) & !1)] = olo;
                        line_buffer[((i >> 1) & 0x7) * GB_VIDEO_HORIZONTAL_PIXELS / 4
                            + ((i >> 3) | 1)] = ohi;
                        i += 2;
                    }
                    let start = line_buffer.len() * y;
                    self.buffer[start..start + line_buffer.len()].copy_from_slice(&line_buffer);
                }
                let height = self.current_index * 4 / GB_VIDEO_HORIZONTAL_PIXELS;
                print(height, &self.buffer);
            }
            self.print_wait = -1;
            self.current_index = 0;
        } else if self.print_wait > 0 {
            self.print_wait -= 1;
        }

        self.byte = 0;
        sc
    }
}

impl SioDriver for Printer {
    fn init(&mut self) -> bool {
        Printer::init(self);
        true
    }

    fn deinit(&mut self) {
        Printer::deinit(self);
    }

    fn write_sb(&mut self, _host: &mut dyn SioHost, value: u8) {
        self.byte = value;
    }

    fn write_sc(&mut self, _host: &mut dyn SioHost, value: u8) -> u8 {
        self.write_sc_inner(value)
    }

    fn take_pending_sb(&mut self) -> Option<u8> {
        self.pending_sb.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_is_the_documented_bitmap_size() {
        assert_eq!(BUFFER_SIZE, 11520);
        assert_eq!(Printer::new().buffer.len(), BUFFER_SIZE);
    }
}
