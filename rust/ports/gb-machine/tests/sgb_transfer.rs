//! End-to-end SGB transfer test: gb-video -> gb-machine -> gb-software-renderer.
//!
//! The machine is the only place that can join the video unit's SGB command state with the
//! renderer's transfer capture. This test drives real SGB packets through the joypad register,
//! lets the ported software renderer capture them from its scanlines, and checks that the
//! machine copied the renderer's SGB RAM back into `video.sgb` and that the SGB border pixels
//! changed.

mod support;

use std::cell::RefCell;
use std::rc::Rc;

use gb_machine::{GbMachine, GbModel, MemoryFile, Renderer};
use gb_software_renderer as sw;
use gb_video::{GbModel as VideoModel, SgbMemory, VideoRenderer};

/// The observations the test needs out of the installed renderer, which `GbSystem` only holds
/// behind a trait object.
#[derive(Default)]
struct Probe {
    pixels: Vec<u32>,
    stride: usize,
    sgb: SgbMemory,
}

/// The ported software renderer behind the machine's [`Renderer`] seam.
struct SgbRenderer {
    renderer: sw::Renderer<sw::OwnedMemory>,
    probe: Rc<RefCell<Probe>>,
}

impl SgbRenderer {
    fn new(probe: Rc<RefCell<Probe>>) -> Self {
        Self {
            renderer: sw::Renderer::new(sw::GbModel::SGB, true, sw::OwnedMemory::new()),
            probe,
        }
    }

    fn snapshot_sgb(&mut self) {
        let memory = self.renderer.memory();
        let sgb = &mut self.probe.borrow_mut().sgb;
        store_sgb_block(&mut sgb.char_ram, &memory.sgb_char_ram);
        store_sgb_block(&mut sgb.map_ram, &memory.sgb_map_ram);
        store_sgb_block(&mut sgb.pal_ram, &memory.sgb_pal_ram);
        store_sgb_block(&mut sgb.attribute_files, &memory.sgb_attribute_files);
        store_sgb_block(&mut sgb.attributes, &memory.sgb_attributes);
    }
}

impl VideoRenderer for SgbRenderer {
    fn init(&mut self, model: VideoModel, borders: bool) {
        self.renderer.init(sw::GbModel(model.0), borders);
    }
    fn write_video_register(&mut self, address: u16, value: u8) -> u8 {
        self.renderer.write_video_register(address, value)
    }
    fn write_sgb_packet(&mut self, data: &[u8]) {
        self.renderer.write_sgb_packet(data);
    }
    fn write_vram(&mut self, address: u16) {
        self.renderer.write_vram(address);
    }
    fn write_oam(&mut self, oam: u16) {
        self.renderer.write_oam(oam);
    }
    fn write_palette(&mut self, index: i32, value: u16) {
        self.renderer.write_palette(index, value);
    }
    fn draw_range(&mut self, start_x: i32, end_x: i32, y: i32) {
        self.renderer.draw_range(start_x, end_x, y);
    }
    fn finish_scanline(&mut self, y: i32) {
        self.renderer.finish_scanline(y);
    }
    fn finish_frame(&mut self) {
        self.renderer.finish_frame();
        let (pixels, stride) = self.renderer.get_pixels();
        let mut probe = self.probe.borrow_mut();
        probe.pixels.clear();
        probe.pixels.extend_from_slice(pixels);
        probe.stride = stride;
    }
    fn enable_sgb_border(&mut self, enable: bool) {
        self.renderer.enable_sgb_border(enable);
    }
    fn set_sgb_render_mode(&mut self, mode: i32) {
        self.renderer.sgb_render_mode = mode;
    }
}

impl Renderer for SgbRenderer {
    fn get_pixels(&self) -> (usize, &[u32]) {
        (0, &[])
    }

    fn sync_vram(&mut self, offset: usize, value: u8) {
        if let Some(byte) = self.renderer.memory_mut().vram.get_mut(offset) {
            *byte = value;
        }
    }

    fn sync_oam(&mut self, offset: usize, value: u8) {
        if let Some(byte) = self.renderer.memory_mut().oam.get_mut(offset) {
            *byte = value;
        }
    }

    fn sync_memory(&mut self, vram: &[u8], oam: &[u8]) {
        let memory = self.renderer.memory_mut();
        let vram_len = memory.vram.len().min(vram.len());
        memory.vram[..vram_len].copy_from_slice(&vram[..vram_len]);
        let oam_len = memory.oam.len().min(oam.len());
        memory.oam[..oam_len].copy_from_slice(&oam[..oam_len]);
    }

    fn sync_sgb_memory(&mut self, sgb: &SgbMemory) {
        {
            let memory = self.renderer.memory_mut();
            copy_sgb_block(&mut memory.sgb_char_ram, sgb.char_ram.as_deref());
            copy_sgb_block(&mut memory.sgb_map_ram, sgb.map_ram.as_deref());
            copy_sgb_block(&mut memory.sgb_pal_ram, sgb.pal_ram.as_deref());
            copy_sgb_block(
                &mut memory.sgb_attribute_files,
                sgb.attribute_files.as_deref(),
            );
            copy_sgb_block(&mut memory.sgb_attributes, sgb.attributes.as_deref());
        }
        self.snapshot_sgb();
    }

    fn drain_sgb_transfer(&mut self, sgb: &mut SgbMemory) -> bool {
        if self.renderer.take_sgb_transfer_dirty() {
            {
                let memory = self.renderer.memory();
                store_sgb_block(&mut sgb.char_ram, &memory.sgb_char_ram);
                store_sgb_block(&mut sgb.map_ram, &memory.sgb_map_ram);
                store_sgb_block(&mut sgb.pal_ram, &memory.sgb_pal_ram);
                store_sgb_block(&mut sgb.attribute_files, &memory.sgb_attribute_files);
                store_sgb_block(&mut sgb.attributes, &memory.sgb_attributes);
            }
            self.snapshot_sgb();
        }
        self.renderer.sgb_transfer_active()
    }
}

fn copy_sgb_block(target: &mut [u8], source: Option<&[u8]>) {
    match source {
        Some(source) => {
            let len = target.len().min(source.len());
            target[..len].copy_from_slice(&source[..len]);
            target[len..].fill(0);
        }
        None => target.fill(0),
    }
}

fn store_sgb_block(target: &mut Option<Vec<u8>>, source: &[u8]) {
    match target {
        Some(block) if block.len() == source.len() => block.copy_from_slice(source),
        _ => *target = Some(source.to_vec()),
    }
}

/// Encodes one bit pair on `P1` (`(value >> 4) & 3`).
fn write_joyp(system: &mut gb_machine::GbSystem, value: u8) {
    system.with_memory(|memory, host| memory.store8(host, 0xFF00, value));
}

/// Sends one 16-byte SGB packet over the joypad lines, exactly like the SGB BIOS handshake.
fn send_sgb_packet(system: &mut gb_machine::GbSystem, packet: [u8; 16]) {
    write_joyp(system, 0x00);
    // The first clock advances `sgbBit` from -1 to 0; every bit is a data pulse followed by a
    // clock, and one final clock reaches bit 128 so the latch pulse can fire.
    write_joyp(system, 0x30);
    for bit in 0..128 {
        let data = (packet[bit / 8] >> (bit % 8)) & 1;
        write_joyp(system, if data == 0 { 0x20 } else { 0x10 });
        write_joyp(system, 0x30);
    }
    write_joyp(system, 0x20);
}

fn packet(command: u8, payload: &[u8]) -> [u8; 16] {
    let mut packet = [0u8; 16];
    // Low three bits hold the packet count; `GBVideoWriteSGBPacket` decrements it per packet.
    packet[0] = (command << 3) | 1;
    packet[1..1 + payload.len()].copy_from_slice(payload);
    packet
}

fn machine_with_sgb_rom() -> (GbMachine, Rc<RefCell<Probe>>) {
    let rom = support::test_rom(0x00, 0x03, 0x33);
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut machine = GbMachine::new();
    {
        let mut system = machine.system.borrow_mut();
        system.model = GbModel::SGB;
        assert!(system.load_rom(Box::new(MemoryFile::new(&rom))));
        system.set_renderer(Box::new(SgbRenderer::new(Rc::clone(&probe))));
    }
    machine.reset();
    (machine, probe)
}

/// Writes SGB tile data whose raw colour index is 1 for every background pixel: the lower bit
/// plane is all ones and the upper plane all zeroes. The transfer capture then writes
/// `0xFF, 0x00` per captured byte pair, independent of the DMG palette.
fn make_uniform_row(machine: &mut GbMachine) {
    machine.run_frame();
    let mut system = machine.system.borrow_mut();
    for address in 0x8000u16..0x8800 {
        let value = if address & 1 == 0 { 0xFF } else { 0x00 };
        system.with_memory(|memory, host| memory.store8(host, address, value));
    }
}

fn border_pixel(probe: &Probe, x: usize, y: usize) -> u32 {
    probe.pixels[y * probe.stride + x]
}

#[test]
fn pct_transfer_flows_into_renderer_sgb_ram_and_border() {
    let (mut machine, probe) = machine_with_sgb_rom();

    // The default border mirrored from `video.sgb` at reset is what the renderer starts with.
    {
        let system = machine.system.borrow();
        let defaults = system.video.sgb.clone();
        let mirrored = probe.borrow().sgb.clone();
        assert_eq!(mirrored.char_ram, defaults.char_ram);
        assert_eq!(mirrored.map_ram, defaults.map_ram);
        assert_eq!(mirrored.pal_ram, defaults.pal_ram);
    }

    make_uniform_row(&mut machine);
    {
        let mut system = machine.system.borrow_mut();
        send_sgb_packet(
            &mut system,
            packet(
                0,
                &[
                    0x1F, 0x00, 0xE0, 0x03, 0x00, 0x7C, 0xFF, 0x7F, 0x1F, 0x00, 0xE0, 0x03, 0x00,
                    0x7C,
                ],
            ),
        );
    }
    machine.run_frame();
    let border_before = border_pixel(&probe.borrow(), 0, 0);
    assert_ne!(border_before, 0, "default SGB border was not drawn");

    let map_before = machine
        .system
        .borrow()
        .video
        .sgb
        .map_ram
        .clone()
        .expect("SGB map RAM is allocated");

    // PCT_TRN: capture the 160x144 screen into the SGB map RAM, then regenerate the border.
    {
        let mut system = machine.system.borrow_mut();
        send_sgb_packet(&mut system, packet(20, &[0]));
    }
    for _ in 0..5 {
        machine.run_frame();
    }

    let system = machine.system.borrow();
    let map_after = system
        .video
        .sgb
        .map_ram
        .clone()
        .expect("SGB map RAM is allocated");
    assert_ne!(map_after, map_before, "transfer did not change the map RAM");
    assert_eq!(&map_after[0..2], &[0xFF, 0x00], "captured row encoding");
    assert_eq!(&map_after[2..4], &[0xFF, 0x00]);
    drop(system);

    let probe_ref = probe.borrow();
    assert_eq!(
        probe_ref.sgb.map_ram.as_deref(),
        Some(map_after.as_slice()),
        "renderer and machine SGB map RAM diverged"
    );
    let border_after = border_pixel(&probe_ref, 0, 0);
    assert_ne!(
        border_after, border_before,
        "SGB border did not change after PCT_TRN"
    );
}

#[test]
fn pal_transfer_feeds_pal_set_through_machine() {
    let (mut machine, _probe) = machine_with_sgb_rom();
    make_uniform_row(&mut machine);

    // PAL_TRN captures the screen into the palette RAM (0xFF, 0x00 per pair with a colour-1 row).
    {
        let mut system = machine.system.borrow_mut();
        send_sgb_packet(&mut system, packet(11, &[0]));
    }
    for _ in 0..5 {
        machine.run_frame();
    }

    let pal_ram = machine
        .system
        .borrow()
        .video
        .sgb
        .pal_ram
        .clone()
        .expect("SGB palette RAM is allocated");
    assert_eq!(&pal_ram[0..2], &[0xFF, 0x00]);

    // PAL_SET entry 0 reads the palette RAM `gb-video` now mirrors from the renderer.
    {
        let mut system = machine.system.borrow_mut();
        send_sgb_packet(&mut system, packet(10, &[0x00, 0x00]));
    }
    let system = machine.system.borrow();
    let expected = u16::from_le_bytes([pal_ram[0], pal_ram[1]]);
    assert_eq!(system.video.palette[0], expected);
    assert_eq!(
        system.video.palette[1],
        u16::from_le_bytes([pal_ram[2], pal_ram[3]])
    );
}
