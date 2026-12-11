//! Pocket Cam mapper and its camera capture path.

use crate::{ColorFormat, GB_SIZE_EXTERNAL_RAM, Mbc, MbcHost, sram_bank_at};

pub const GBCAM_WIDTH: usize = 128;
pub const GBCAM_HEIGHT: usize = 112;
const GBCAM_REGISTERS: usize = 0x36;

/// `struct GBPocketCamState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PocketCamState {
    pub registers_active: bool,
    pub registers: [u8; GBCAM_REGISTERS],
}

impl Default for PocketCamState {
    fn default() -> Self {
        Self {
            registers_active: false,
            registers: [0; GBCAM_REGISTERS],
        }
    }
}

/// `mColorConvert(color, format, mCOLOR_L8)`.
fn color_to_l8(color: u32, format: ColorFormat) -> u32 {
    if format == ColorFormat::L8 {
        return color;
    }
    let (r, g, b) = match format {
        ColorFormat::Xbgr8 | ColorFormat::Abgr8 => {
            (color & 0xFF, (color >> 8) & 0xFF, (color >> 16) & 0xFF)
        }
        ColorFormat::Xrgb8 | ColorFormat::Argb8 => {
            ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF)
        }
        ColorFormat::Bgrx8 | ColorFormat::Bgra8 => (
            (color >> 8) & 0xFF,
            (color >> 16) & 0xFF,
            (color >> 24) & 0xFF,
        ),
        ColorFormat::Rgbx8 | ColorFormat::Rgba8 => (
            (color >> 24) & 0xFF,
            (color >> 16) & 0xFF,
            (color >> 8) & 0xFF,
        ),
        ColorFormat::Bgr5 | ColorFormat::Abgr5 => (
            ((color & 0x1F) * 0x21) >> 2,
            (((color >> 5) & 0x1F) * 0x21) >> 2,
            (((color >> 10) & 0x1F) * 0x21) >> 2,
        ),
        ColorFormat::Rgb5 | ColorFormat::Argb5 => (
            (((color >> 10) & 0x1F) * 0x21) >> 2,
            (((color >> 5) & 0x1F) * 0x21) >> 2,
            ((color & 0x1F) * 0x21) >> 2,
        ),
        ColorFormat::Bgr565 => (
            ((color & 0x1F) * 0x21) >> 2,
            (((color >> 5) & 0x3F) * 0x41) >> 4,
            (((color >> 11) & 0x1F) * 0x21) >> 2,
        ),
        ColorFormat::Rgb565 => (
            (((color >> 11) & 0x1F) * 0x21) >> 2,
            (((color >> 5) & 0x3F) * 0x41) >> 4,
            ((color & 0x1F) * 0x21) >> 2,
        ),
        ColorFormat::Bgra5 => (
            (((color >> 1) & 0x1F) * 0x21) >> 2,
            (((color >> 6) & 0x1F) * 0x21) >> 2,
            (((color >> 11) & 0x1F) * 0x21) >> 2,
        ),
        ColorFormat::Rgba5 => (
            (((color >> 11) & 0x1F) * 0x21) >> 2,
            (((color >> 6) & 0x1F) * 0x21) >> 2,
            (((color >> 1) & 0x1F) * 0x21) >> 2,
        ),
        ColorFormat::L8 => (color, color, color),
    };
    (55 * r + 184 * g + 18 * b) >> 8
}

fn pixel_at(data: &[u8], index: usize, format: ColorFormat) -> u32 {
    match format {
        ColorFormat::Xbgr8
        | ColorFormat::Xrgb8
        | ColorFormat::Argb8
        | ColorFormat::Abgr8
        | ColorFormat::Bgrx8
        | ColorFormat::Rgbx8
        | ColorFormat::Rgba8
        | ColorFormat::Bgra8 => {
            let start = index * 4;
            if start + 4 <= data.len() {
                u32::from_le_bytes([
                    data[start],
                    data[start + 1],
                    data[start + 2],
                    data[start + 3],
                ])
            } else {
                0
            }
        }
        ColorFormat::Bgr5
        | ColorFormat::Rgb5
        | ColorFormat::Argb5
        | ColorFormat::Abgr5
        | ColorFormat::Bgr565
        | ColorFormat::Rgb565
        | ColorFormat::Bgra5
        | ColorFormat::Rgba5 => {
            let start = index * 2;
            if start + 2 <= data.len() {
                u16::from_le_bytes([data[start], data[start + 1]]) as u32
            } else {
                0
            }
        }
        ColorFormat::L8 => data.get(index).copied().unwrap_or(0) as u32,
    }
}

impl Mbc {
    pub(crate) fn pocket_cam_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let bank = (value & 0x3F) as i32;
        match address >> 13 {
            0x0 => match value {
                0 => self.sram_access = false,
                0xA => {
                    self.sram_access = true;
                    let current = self.sram_current_bank;
                    self.switch_sram_bank(host, current);
                }
                _ => {}
            },
            0x1 => self.switch_bank(host, bank),
            0x2 => {
                if value < 0x10 {
                    self.switch_sram_bank(host, value as i32);
                    self.ensure_pocket_cam().registers_active = false;
                    self.direct_sram_access = true;
                } else {
                    self.ensure_pocket_cam().registers_active = true;
                    self.direct_sram_access = false;
                }
            }
            0x5 => {
                if !self.ensure_pocket_cam().registers_active {
                    return;
                }
                let address = address & 0x7F;
                let mut value = value;
                if address == 0 && value & 1 != 0 {
                    value &= 6;
                    self.pocket_cam_capture(host);
                }
                if (address as usize) < GBCAM_REGISTERS {
                    self.ensure_pocket_cam().registers[address as usize] = value;
                }
            }
            _ => {}
        }
    }

    pub(crate) fn pocket_cam_read<H: MbcHost>(&self, host: &H, address: u16) -> u8 {
        let state = match &self.state {
            crate::MbcState::PocketCam(s) => s,
            _ => return 0xFF,
        };
        if state.registers_active {
            if address & 0x7F == 0 {
                return state.registers[0];
            }
            return 0;
        }
        sram_bank_at(
            host,
            self.sram_bank_offset,
            (address as usize) & (GB_SIZE_EXTERNAL_RAM - 1),
        )
    }

    fn pocket_cam_capture<H: MbcHost>(&mut self, host: &mut H) {
        if !host.has_camera() {
            return;
        }
        let registers = self.ensure_pocket_cam().registers;
        let grays = {
            let image = match host.request_camera_image() {
                Some(image) => image,
                None => return,
            };
            let mut grays = vec![0u8; GBCAM_WIDTH * GBCAM_HEIGHT];
            for y in 0..GBCAM_HEIGHT {
                for x in 0..GBCAM_WIDTH {
                    let index = y * image.stride + x;
                    let color = pixel_at(image.data, index, image.format);
                    grays[y * GBCAM_WIDTH + x] = color_to_l8(color, image.format) as u8;
                }
            }
            grays
        };

        let exposure = ((registers[2] as u32) << 8) | registers[3] as u32;
        let sram = host.sram_mut();
        let plane_start = 0x100usize;
        let plane_len = GBCAM_HEIGHT * GBCAM_WIDTH / 4;
        let end = (plane_start + plane_len).min(sram.len());
        if end > plane_start {
            sram[plane_start..end].fill(0);
        }
        for y in 0..GBCAM_HEIGHT {
            for x in 0..GBCAM_WIDTH {
                let mut gray = grays[y * GBCAM_WIDTH + x] as u32;
                gray = (gray + 1) * exposure / 0x100;
                let matrix_entry = 3 * ((x & 3) + 4 * (y & 3));
                gray = if gray < registers[matrix_entry + 6] as u32 {
                    0x101
                } else if gray < registers[matrix_entry + 7] as u32 {
                    0x100
                } else if gray < registers[matrix_entry + 8] as u32 {
                    0x001
                } else {
                    0
                };
                let coord = (((x >> 3) & 0xF) * 8 + (y & 0x7)) * 2 + (y & !0x7) * 0x20;
                let byte = plane_start + coord;
                if byte + 1 < sram.len() {
                    let existing = u16::from_le_bytes([sram[byte], sram[byte + 1]]);
                    let existing = existing | ((gray << (7 - (x & 7))) as u16);
                    let bytes = existing.to_le_bytes();
                    sram[byte] = bytes[0];
                    sram[byte + 1] = bytes[1];
                }
            }
        }
    }
}
