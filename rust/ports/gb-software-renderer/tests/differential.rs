//! Differential tests against the C renderer in `src/gb/renderers/software.c`.
//!
//! Every scenario initializes VRAM, OAM, palettes and registers, drives both implementations
//! through the same callback sequence, and compares the complete 256x224 frame (which contains
//! the 160x144 screen at (0,0) for DMG/CGB and at (48,40) for SGB borders) byte for byte.
//!
//! The corpus covers DMG, MGB, SGB, CGB, SCGB and AGB models; random VRAM/OAM/palette/register
//! state; CGB tile attributes in bank 1; random mid-scanline register, palette and VRAM writes;
//! window edges (`WX` 0..255, `WY` 0..160); sprite priority and overlap; disabled layers;
//! highlights; SGB attribute packets, SGB transfers and SGB border rendering; and `putPixels`.

use std::ffi::c_void;

use gb_software_renderer::{
    GB_REG_BGP, GB_REG_LCDC, GB_REG_OBP0, GB_REG_OBP1, GB_REG_SCX, GB_REG_SCY, GB_REG_WX,
    GB_REG_WY, GbModel, OwnedMemory, Renderer,
};

const VRAM_SIZE: usize = 0x4000;
const OAM_SIZE: usize = 0xA0;
const SGB_CHAR: usize = 0x2000;
const SGB_MAP: usize = 0x1000;
const SGB_PAL: usize = 0x1000;
const SGB_ATTR: usize = 90 * 45;
const SGB_ATF: usize = 0x1000;
const PIXELS: usize = 256 * 224;

type SgbMemory = (
    [u8; SGB_CHAR],
    [u8; SGB_MAP],
    [u8; SGB_PAL],
    [u8; SGB_ATTR],
    [u8; SGB_ATF],
);
type Frame = Vec<u32>;

#[allow(dead_code)]
unsafe extern "C" {
    fn oracle_renderer_new() -> *mut c_void;
    fn oracle_renderer_free(handle: *mut c_void);
    fn oracle_init(handle: *mut c_void, model: i32, borders: bool);
    fn oracle_write_register(handle: *mut c_void, address: u16, value: u8) -> u8;
    fn oracle_write_palette(handle: *mut c_void, index: i32, value: u16);
    fn oracle_write_vram(handle: *mut c_void, address: u16);
    fn oracle_write_oam(handle: *mut c_void, oam: u16);
    fn oracle_write_sgb_packet(handle: *mut c_void, data: *const u8);
    fn oracle_draw_range(handle: *mut c_void, start_x: i32, end_x: i32, y: i32);
    fn oracle_finish_scanline(handle: *mut c_void, y: i32);
    fn oracle_finish_frame(handle: *mut c_void);
    fn oracle_enable_sgb_border(handle: *mut c_void, enable: bool);
    fn oracle_pixel_stride(handle: *mut c_void) -> usize;
    fn oracle_get_pixels(handle: *mut c_void, out: *mut u32);
    fn oracle_put_pixels(handle: *mut c_void, stride: usize, pixels: *const u32);
    fn oracle_set_vram(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_set_oam(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_set_vram_byte(handle: *mut c_void, address: u32, value: u8);
    fn oracle_set_oam_byte(handle: *mut c_void, index: u32, value: u8);
    fn oracle_set_sgb_memory(
        handle: *mut c_void,
        char_ram: *const u8,
        char_size: usize,
        map_ram: *const u8,
        map_size: usize,
        pal_ram: *const u8,
        pal_size: usize,
        attrs: *const u8,
        attrs_size: usize,
        atf: *const u8,
        atf_size: usize,
    );
    fn oracle_get_sgb_memory(
        handle: *mut c_void,
        char_ram: *mut u8,
        map_ram: *mut u8,
        pal_ram: *mut u8,
        attrs: *mut u8,
        atf: *mut u8,
    );
    fn oracle_set_disable_bg(handle: *mut c_void, value: bool);
    fn oracle_set_disable_obj(handle: *mut c_void, value: bool);
    fn oracle_set_disable_win(handle: *mut c_void, value: bool);
    fn oracle_set_highlight_bg(handle: *mut c_void, value: bool);
    fn oracle_set_highlight_win(handle: *mut c_void, value: bool);
    fn oracle_set_highlight_obj(handle: *mut c_void, index: i32, value: bool);
    fn oracle_set_highlight_color(handle: *mut c_void, color: u32);
    fn oracle_set_highlight_amount(handle: *mut c_void, amount: u8);
    fn oracle_set_sgb_render_mode(handle: *mut c_void, mode: i32);
}

trait Target {
    fn init(&mut self, model: u8, borders: bool);
    fn write_register(&mut self, address: u16, value: u8);
    fn write_palette(&mut self, index: i32, value: u16);
    fn write_vram(&mut self, address: u16);
    fn write_oam(&mut self, oam: u16);
    fn write_sgb_packet(&mut self, data: &[u8]);
    fn draw_range(&mut self, start_x: i32, end_x: i32, y: i32);
    fn finish_scanline(&mut self, y: i32);
    fn finish_frame(&mut self);
    fn enable_sgb_border(&mut self, enable: bool);
    fn set_vram(&mut self, data: &[u8]);
    fn set_oam(&mut self, data: &[u8]);
    fn set_vram_byte(&mut self, address: usize, value: u8);
    fn set_oam_byte(&mut self, index: usize, value: u8);
    fn set_sgb_memory(&mut self, memory: &SgbMemory);
    fn get_sgb_memory(&mut self) -> SgbMemory;
    fn set_disable_bg(&mut self, value: bool);
    fn set_disable_obj(&mut self, value: bool);
    fn set_disable_win(&mut self, value: bool);
    fn set_highlight_bg(&mut self, value: bool);
    fn set_highlight_win(&mut self, value: bool);
    fn set_highlight_obj(&mut self, index: usize, value: bool);
    fn set_highlight_color(&mut self, color: u32);
    fn set_highlight_amount(&mut self, amount: u8);
    fn set_sgb_render_mode(&mut self, mode: i32);
    fn put_pixels(&mut self, stride: usize, pixels: &[u32]);
    fn frame(&mut self) -> Frame;
}

struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    fn new() -> Self {
        let handle = unsafe { oracle_renderer_new() };
        assert!(!handle.is_null());
        Self { handle }
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_renderer_free(self.handle) };
    }
}

impl Target for Oracle {
    fn init(&mut self, model: u8, borders: bool) {
        unsafe { oracle_init(self.handle, i32::from(model), borders) };
    }
    fn write_register(&mut self, address: u16, value: u8) {
        unsafe { oracle_write_register(self.handle, address, value) };
    }
    fn write_palette(&mut self, index: i32, value: u16) {
        unsafe { oracle_write_palette(self.handle, index, value) };
    }
    fn write_vram(&mut self, address: u16) {
        unsafe { oracle_write_vram(self.handle, address) };
    }
    fn write_oam(&mut self, oam: u16) {
        unsafe { oracle_write_oam(self.handle, oam) };
    }
    fn write_sgb_packet(&mut self, data: &[u8]) {
        unsafe { oracle_write_sgb_packet(self.handle, data.as_ptr()) };
    }
    fn draw_range(&mut self, start_x: i32, end_x: i32, y: i32) {
        unsafe { oracle_draw_range(self.handle, start_x, end_x, y) };
    }
    fn finish_scanline(&mut self, y: i32) {
        unsafe { oracle_finish_scanline(self.handle, y) };
    }
    fn finish_frame(&mut self) {
        unsafe { oracle_finish_frame(self.handle) };
    }
    fn enable_sgb_border(&mut self, enable: bool) {
        unsafe { oracle_enable_sgb_border(self.handle, enable) };
    }
    fn set_vram(&mut self, data: &[u8]) {
        unsafe { oracle_set_vram(self.handle, data.as_ptr(), data.len()) };
    }
    fn set_oam(&mut self, data: &[u8]) {
        unsafe { oracle_set_oam(self.handle, data.as_ptr(), data.len()) };
    }
    fn set_vram_byte(&mut self, address: usize, value: u8) {
        unsafe { oracle_set_vram_byte(self.handle, address as u32, value) };
    }
    fn set_oam_byte(&mut self, index: usize, value: u8) {
        unsafe { oracle_set_oam_byte(self.handle, index as u32, value) };
    }
    fn set_sgb_memory(&mut self, memory: &SgbMemory) {
        unsafe {
            oracle_set_sgb_memory(
                self.handle,
                memory.0.as_ptr(),
                SGB_CHAR,
                memory.1.as_ptr(),
                SGB_MAP,
                memory.2.as_ptr(),
                SGB_PAL,
                memory.3.as_ptr(),
                SGB_ATTR,
                memory.4.as_ptr(),
                SGB_ATF,
            );
        }
    }
    fn get_sgb_memory(&mut self) -> SgbMemory {
        let mut out = empty_sgb_memory();
        unsafe {
            oracle_get_sgb_memory(
                self.handle,
                out.0.as_mut_ptr(),
                out.1.as_mut_ptr(),
                out.2.as_mut_ptr(),
                out.3.as_mut_ptr(),
                out.4.as_mut_ptr(),
            );
        }
        out
    }
    fn set_disable_bg(&mut self, value: bool) {
        unsafe { oracle_set_disable_bg(self.handle, value) };
    }
    fn set_disable_obj(&mut self, value: bool) {
        unsafe { oracle_set_disable_obj(self.handle, value) };
    }
    fn set_disable_win(&mut self, value: bool) {
        unsafe { oracle_set_disable_win(self.handle, value) };
    }
    fn set_highlight_bg(&mut self, value: bool) {
        unsafe { oracle_set_highlight_bg(self.handle, value) };
    }
    fn set_highlight_win(&mut self, value: bool) {
        unsafe { oracle_set_highlight_win(self.handle, value) };
    }
    fn set_highlight_obj(&mut self, index: usize, value: bool) {
        unsafe { oracle_set_highlight_obj(self.handle, index as i32, value) };
    }
    fn set_highlight_color(&mut self, color: u32) {
        unsafe { oracle_set_highlight_color(self.handle, color) };
    }
    fn set_highlight_amount(&mut self, amount: u8) {
        unsafe { oracle_set_highlight_amount(self.handle, amount) };
    }
    fn set_sgb_render_mode(&mut self, mode: i32) {
        unsafe { oracle_set_sgb_render_mode(self.handle, mode) };
    }
    fn put_pixels(&mut self, stride: usize, pixels: &[u32]) {
        unsafe { oracle_put_pixels(self.handle, stride, pixels.as_ptr()) };
    }
    fn frame(&mut self) -> Frame {
        let mut pixels = vec![0u32; PIXELS];
        unsafe { oracle_get_pixels(self.handle, pixels.as_mut_ptr()) };
        pixels
    }
}

struct RustRenderer {
    renderer: Renderer<OwnedMemory>,
}

impl RustRenderer {
    fn new() -> Self {
        Self {
            renderer: Renderer::new(GbModel::DMG, false, OwnedMemory::new()),
        }
    }
}

impl Target for RustRenderer {
    fn init(&mut self, model: u8, borders: bool) {
        self.renderer.init(GbModel(model), borders);
    }
    fn write_register(&mut self, address: u16, value: u8) {
        self.renderer.write_video_register(address, value);
    }
    fn write_palette(&mut self, index: i32, value: u16) {
        self.renderer.write_palette(index, value);
    }
    fn write_vram(&mut self, address: u16) {
        self.renderer.write_vram(address);
    }
    fn write_oam(&mut self, oam: u16) {
        self.renderer.write_oam(oam);
    }
    fn write_sgb_packet(&mut self, data: &[u8]) {
        self.renderer.write_sgb_packet(data);
    }
    fn draw_range(&mut self, start_x: i32, end_x: i32, y: i32) {
        self.renderer.draw_range(start_x, end_x, y);
    }
    fn finish_scanline(&mut self, y: i32) {
        self.renderer.finish_scanline(y);
    }
    fn finish_frame(&mut self) {
        self.renderer.finish_frame();
    }
    fn enable_sgb_border(&mut self, enable: bool) {
        self.renderer.enable_sgb_border(enable);
    }
    fn set_vram(&mut self, data: &[u8]) {
        self.renderer.memory_mut().vram[..data.len()].copy_from_slice(data);
    }
    fn set_oam(&mut self, data: &[u8]) {
        self.renderer.memory_mut().oam[..data.len()].copy_from_slice(data);
    }
    fn set_vram_byte(&mut self, address: usize, value: u8) {
        self.renderer.memory_mut().vram[address] = value;
    }
    fn set_oam_byte(&mut self, index: usize, value: u8) {
        self.renderer.memory_mut().oam[index] = value;
    }
    fn set_sgb_memory(&mut self, memory: &SgbMemory) {
        let target = self.renderer.memory_mut();
        target.sgb_char_ram.copy_from_slice(&memory.0);
        target.sgb_map_ram.copy_from_slice(&memory.1);
        target.sgb_pal_ram.copy_from_slice(&memory.2);
        target.sgb_attributes.copy_from_slice(&memory.3);
        target.sgb_attribute_files.copy_from_slice(&memory.4);
    }
    fn get_sgb_memory(&mut self) -> SgbMemory {
        let source = self.renderer.memory();
        let mut out = empty_sgb_memory();
        out.0.copy_from_slice(&source.sgb_char_ram);
        out.1.copy_from_slice(&source.sgb_map_ram);
        out.2.copy_from_slice(&source.sgb_pal_ram);
        out.3.copy_from_slice(&source.sgb_attributes);
        out.4.copy_from_slice(&source.sgb_attribute_files);
        out
    }
    fn set_disable_bg(&mut self, value: bool) {
        self.renderer.disable_bg = value;
    }
    fn set_disable_obj(&mut self, value: bool) {
        self.renderer.disable_obj = value;
    }
    fn set_disable_win(&mut self, value: bool) {
        self.renderer.disable_win = value;
    }
    fn set_highlight_bg(&mut self, value: bool) {
        self.renderer.highlight_bg = value;
    }
    fn set_highlight_win(&mut self, value: bool) {
        self.renderer.highlight_win = value;
    }
    fn set_highlight_obj(&mut self, index: usize, value: bool) {
        self.renderer.highlight_obj[index] = value;
    }
    fn set_highlight_color(&mut self, color: u32) {
        self.renderer.highlight_color = color;
    }
    fn set_highlight_amount(&mut self, amount: u8) {
        self.renderer.highlight_amount = amount;
    }
    fn set_sgb_render_mode(&mut self, mode: i32) {
        self.renderer.sgb_render_mode = mode;
    }
    fn put_pixels(&mut self, stride: usize, pixels: &[u32]) {
        self.renderer.put_pixels(stride, pixels);
    }
    fn frame(&mut self) -> Frame {
        self.renderer.get_pixels().0.to_vec()
    }
}

#[derive(Clone, Copy)]
enum Op {
    Register(u16, u8),
    Palette(i32, u16),
    Vram(usize, u8),
    Oam(usize, u8),
    DisableBg(bool),
    DisableObj(bool),
    DisableWin(bool),
}

#[derive(Clone)]
struct Step {
    start_x: i32,
    end_x: i32,
    ops: Vec<Op>,
}

struct Script {
    lines: Vec<Vec<Step>>,
}

impl Script {
    fn full() -> Self {
        Self {
            lines: (0..144)
                .map(|_| {
                    vec![Step {
                        start_x: 0,
                        end_x: 160,
                        ops: Vec::new(),
                    }]
                })
                .collect(),
        }
    }

    fn line(&mut self, y: usize) -> &mut Vec<Step> {
        &mut self.lines[y]
    }
}

fn apply(ops: &[Op], target: &mut dyn Target) {
    for op in ops {
        match *op {
            Op::Register(address, value) => target.write_register(address, value),
            Op::Palette(index, value) => target.write_palette(index, value),
            Op::Vram(address, value) => target.set_vram_byte(address, value),
            Op::Oam(index, value) => target.set_oam_byte(index, value),
            Op::DisableBg(value) => target.set_disable_bg(value),
            Op::DisableObj(value) => target.set_disable_obj(value),
            Op::DisableWin(value) => target.set_disable_win(value),
        }
    }
}

fn run_script(oracle: &mut Oracle, rust: &mut RustRenderer, script: &Script, frames: usize) {
    for _ in 0..frames {
        for (y, steps) in script.lines.iter().enumerate() {
            for step in steps {
                apply(&step.ops, oracle);
                apply(&step.ops, rust);
                oracle.draw_range(step.start_x, step.end_x, y as i32);
                rust.draw_range(step.start_x, step.end_x, y as i32);
            }
            oracle.finish_scanline(y as i32);
            rust.finish_scanline(y as i32);
        }
        oracle.finish_frame();
        rust.finish_frame();
        let expected = oracle.frame();
        let actual = rust.frame();
        assert_eq!(expected, actual, "frame mismatch on line corpus");
        assert!(
            actual.iter().any(|&pixel| pixel != 0),
            "frame corpus produced a blank frame; the harness is not driving the renderer"
        );
    }
}

struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }

    fn fill(&mut self, data: &mut [u8]) {
        for byte in data {
            *byte = (self.next() >> 24) as u8;
        }
    }
}

fn random_palette(rng: &mut Rng) -> Vec<(i32, u16)> {
    (0..64)
        .map(|index| (index, (rng.next() & 0x7FFF) as u16))
        .collect()
}

fn random_register_ops(rng: &mut Rng) -> Vec<Op> {
    let mut ops = vec![
        Op::Register(GB_REG_LCDC, (rng.next() >> 20) as u8),
        Op::Register(GB_REG_SCX, (rng.next() >> 24) as u8),
        Op::Register(GB_REG_SCY, (rng.next() >> 24) as u8),
        Op::Register(GB_REG_WX, (rng.next() >> 24) as u8),
        Op::Register(GB_REG_WY, (rng.next() >> 24) as u8),
        Op::Register(GB_REG_BGP, (rng.next() >> 24) as u8),
        Op::Register(GB_REG_OBP0, (rng.next() >> 24) as u8),
        Op::Register(GB_REG_OBP1, (rng.next() >> 24) as u8),
    ];
    let doubled = ops.clone();
    ops.extend(doubled);
    ops
}

fn random_mid_op(rng: &mut Rng) -> Op {
    match rng.below(13) {
        0 => Op::Register(GB_REG_LCDC, (rng.next() >> 20) as u8),
        1 => Op::Register(GB_REG_SCX, (rng.next() >> 24) as u8),
        2 => Op::Register(GB_REG_SCY, (rng.next() >> 24) as u8),
        3 => Op::Register(GB_REG_WX, (rng.next() >> 24) as u8),
        4 => Op::Register(GB_REG_WY, (rng.next() >> 24) as u8),
        5 => Op::Register(GB_REG_BGP, (rng.next() >> 24) as u8),
        6 => Op::Palette(rng.below(64) as i32, (rng.next() & 0x7FFF) as u16),
        7 => Op::Vram(
            rng.below(VRAM_SIZE as u64) as usize,
            (rng.next() >> 24) as u8,
        ),
        8 => Op::Oam(
            rng.below(OAM_SIZE as u64) as usize,
            (rng.next() >> 24) as u8,
        ),
        9 => Op::DisableBg(rng.below(2) == 0),
        10 => Op::DisableObj(rng.below(2) == 0),
        11 => Op::DisableWin(rng.below(2) == 0),
        _ => Op::Register(GB_REG_OBP0, (rng.next() >> 24) as u8),
    }
}

fn setup_machine(
    oracle: &mut Oracle,
    rust: &mut RustRenderer,
    rng: &mut Rng,
    palette: &[(i32, u16)],
) -> (Vec<u8>, [u8; 160]) {
    let mut vram = vec![0u8; VRAM_SIZE];
    rng.fill(&mut vram);
    let mut oam = [0u8; 160];
    rng.fill(&mut oam);
    oracle.set_vram(&vram);
    rust.set_vram(&vram);
    oracle.set_oam(&oam);
    rust.set_oam(&oam);
    for &(index, value) in palette {
        oracle.write_palette(index, value);
        rust.write_palette(index, value);
    }
    (vram, oam)
}

fn random_frame_script(rng: &mut Rng, split_lines: usize) -> Script {
    let mut script = Script::full();
    for y in 0..144 {
        if rng.below(144) < split_lines as u64 {
            let split = 1 + rng.below(158) as i32;
            let mut steps = vec![Step {
                start_x: 0,
                end_x: split,
                ops: Vec::new(),
            }];
            let mut ops = vec![random_mid_op(rng)];
            if rng.below(2) == 0 {
                ops.push(random_mid_op(rng));
            }
            steps.push(Step {
                start_x: split,
                end_x: 160,
                ops,
            });
            *script.line(y) = steps;
        }
    }
    for step in script.lines.iter_mut().flatten() {
        if step.ops.is_empty() && rng.below(4) == 0 {
            step.ops.push(random_mid_op(rng));
        }
    }
    script
}

fn run_random(model: u8, seed: u64, frames: usize, split_lines: usize) {
    let mut rng = Rng::new(seed);
    let palette = random_palette(&mut rng);
    let mut oracle = Oracle::new();
    let mut rust = RustRenderer::new();
    oracle.init(model, false);
    rust.init(model, false);
    setup_machine(&mut oracle, &mut rust, &mut rng, &palette);
    for op in random_register_ops(&mut rng) {
        if let Op::Register(address, value) = op {
            oracle.write_register(address, value);
            rust.write_register(address, value);
        }
    }
    oracle.write_vram(0x1234);
    rust.write_vram(0x1234);
    oracle.write_oam(5);
    rust.write_oam(5);
    let script = random_frame_script(&mut rng, split_lines);
    run_script(&mut oracle, &mut rust, &script, frames);
}

#[test]
fn dmg_random_frames() {
    for seed in 1..=8 {
        run_random(GbModel::DMG.0, seed * 7919, 2, 40);
    }
}

#[test]
fn mgb_random_frames() {
    for seed in 1..=4 {
        run_random(GbModel::MGB.0, seed * 104_729, 2, 30);
    }
}

#[test]
fn cgb_random_frames() {
    for seed in 1..=8 {
        run_random(GbModel::CGB.0, seed * 15_485_863, 3, 60);
    }
}

#[test]
fn scgb_random_frames() {
    for seed in 1..=3 {
        run_random(GbModel::SCGB.0, seed * 32_452_843, 2, 40);
    }
}

#[test]
fn agb_palette_frames() {
    for seed in 1..=6 {
        run_random(GbModel::AGB.0, seed * 2_654_435_761, 2, 50);
    }
}

#[test]
fn window_edges() {
    let palette: Vec<(i32, u16)> = (0..64).map(|i| (i, 0x5000 | i as u16)).collect();
    for &model in &[GbModel::DMG.0, GbModel::CGB.0] {
        for wx in [0u8, 1, 6, 7, 8, 100, 159, 160, 166, 167, 0xFF] {
            for wy in [0u8, 1, 71, 142, 143, 144, 160] {
                let mut oracle = Oracle::new();
                let mut rust = RustRenderer::new();
                oracle.init(model, false);
                rust.init(model, false);
                let mut rng = Rng::new(u64::from(wx) << 9 | u64::from(wy) | 1);
                setup_machine(&mut oracle, &mut rust, &mut rng, &palette);
                let ops = [
                    Op::Register(GB_REG_LCDC, 0x01 | 0x20 | 0x10 | 0x08),
                    Op::Register(GB_REG_SCX, 3),
                    Op::Register(GB_REG_SCY, 2),
                    Op::Register(GB_REG_WX, wx),
                    Op::Register(GB_REG_WY, wy),
                ];
                for op in ops {
                    apply(&[op], &mut oracle);
                    apply(&[op], &mut rust);
                }
                let mut script = Script::full();
                // A mid-line WX/WY write after dot 80 exercises updateWindow on every line
                // whose window is already visible, and the window-edge transitions otherwise.
                for y in 0..144 {
                    let mut steps = vec![Step {
                        start_x: 0,
                        end_x: 80,
                        ops: Vec::new(),
                    }];
                    let mid = if y & 1 == 0 {
                        vec![Op::Register(GB_REG_WX, wx.wrapping_add(1))]
                    } else {
                        vec![Op::Register(GB_REG_WY, wy.wrapping_add(1))]
                    };
                    steps.push(Step {
                        start_x: 80,
                        end_x: 160,
                        ops: mid,
                    });
                    *script.line(y) = steps;
                }
                run_script(&mut oracle, &mut rust, &script, 2);
            }
        }
    }
}

#[test]
fn sprite_priority_and_overlap() {
    let palette: Vec<(i32, u16)> = (0..64).map(|i| (i, 0x1234 ^ (i as u16 * 0x111))).collect();
    for &model in &[GbModel::DMG.0, GbModel::CGB.0, GbModel::AGB.0] {
        let mut oracle = Oracle::new();
        let mut rust = RustRenderer::new();
        oracle.init(model, false);
        rust.init(model, false);
        let mut rng = Rng::new(0x5EED_0001);
        let _ = setup_machine(&mut oracle, &mut rust, &mut rng, &palette);

        // Ten sprites on the same line, deliberately overlapping: shared X, 8x16 tiles, both
        // flips, both CGB banks, both priorities and both DMG palettes.
        for index in 0..10usize {
            let x = 72u8 + (index as u8 & 3);
            let base = index * 4;
            let oam = [
                60 + index as u8,
                x,
                (index as u8).wrapping_mul(3),
                0x20 | ((index as u8 & 1) << 4)
                    | (((index as u8 >> 1) & 1) << 5)
                    | (((index as u8 >> 2) & 1) << 6)
                    | (((index as u8 >> 3) & 1) << 7)
                    | ((index as u8) & 7),
            ];
            for (offset, &value) in oam.iter().enumerate() {
                oracle.set_oam_byte(base + offset, value);
                rust.set_oam_byte(base + offset, value);
            }
        }
        // The rest of OAM holds sprites off-screen so the ten-sprite limit selects a mix.
        for index in 10..40 {
            oracle.set_oam_byte(index * 4, 0);
            rust.set_oam_byte(index * 4, 0);
        }
        let mut ops = vec![
            Op::Register(GB_REG_LCDC, 0x80 | 0x02 | 0x04 | 0x01 | 0x10),
            Op::Register(GB_REG_OBP0, 0x1B),
            Op::Register(GB_REG_OBP1, 0xE4),
            Op::Register(GB_REG_BGP, 0xE4),
            Op::Register(GB_REG_SCX, 4),
        ];
        ops.push(Op::Register(GB_REG_SCY, 1));
        for op in ops {
            apply(&[op], &mut oracle);
            apply(&[op], &mut rust);
        }
        let mut script = Script::full();
        for step in script.lines.iter_mut().flatten() {
            step.end_x = 160;
        }
        run_script(&mut oracle, &mut rust, &script, 2);
    }
}

#[test]
fn disabled_layers_and_lcd_off() {
    let palette: Vec<(i32, u16)> = (0..64).map(|i| (i, 0x7C00 | i as u16)).collect();
    let mut oracle = Oracle::new();
    let mut rust = RustRenderer::new();
    let mut rng = Rng::new(0xD15A_B1E5);
    setup_machine(&mut oracle, &mut rust, &mut rng, &palette);
    for (disable_bg, disable_obj, disable_win) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, true, true),
    ] {
        oracle.set_disable_bg(disable_bg);
        rust.set_disable_bg(disable_bg);
        oracle.set_disable_obj(disable_obj);
        rust.set_disable_obj(disable_obj);
        oracle.set_disable_win(disable_win);
        rust.set_disable_win(disable_win);
        for &lcdc in &[0x91u8, 0x00, 0xE7, 0xFF] {
            oracle.init(GbModel::CGB.0, false);
            rust.init(GbModel::CGB.0, false);
            oracle.write_register(GB_REG_LCDC, lcdc);
            rust.write_register(GB_REG_LCDC, lcdc);
            oracle.write_palette(0, 0x1234);
            rust.write_palette(0, 0x1234);
            let script = Script::full();
            for (y, steps) in script.lines.iter().enumerate() {
                for step in steps {
                    oracle.draw_range(step.start_x, step.end_x, y as i32);
                    rust.draw_range(step.start_x, step.end_x, y as i32);
                }
                oracle.finish_scanline(y as i32);
                rust.finish_scanline(y as i32);
            }
            oracle.finish_frame();
            rust.finish_frame();
            assert_eq!(oracle.frame(), rust.frame());
        }
    }
}

#[test]
fn highlights() {
    let palette: Vec<(i32, u16)> = (0..64).map(|i| (i, 0x4210 ^ (i as u16 * 0x321))).collect();
    for &model in &[GbModel::DMG.0, GbModel::CGB.0, GbModel::SGB.0] {
        for amount in [0u8, 1, 8, 15, 16, 40, 255] {
            let mut oracle = Oracle::new();
            let mut rust = RustRenderer::new();
            oracle.init(model, false);
            rust.init(model, false);
            let mut rng = Rng::new(0xBEEF_0000 | u64::from(amount));
            setup_machine(&mut oracle, &mut rust, &mut rng, &palette);
            let ops = [
                Op::Register(GB_REG_LCDC, 0xB1),
                Op::Register(GB_REG_SCX, 2),
                Op::Register(GB_REG_SCY, 4),
                Op::Register(GB_REG_WX, 20),
                Op::Register(GB_REG_WY, 30),
                Op::Register(GB_REG_BGP, 0xE4),
                Op::Register(GB_REG_OBP0, 0x1B),
            ];
            for op in ops {
                apply(&[op], &mut oracle);
                apply(&[op], &mut rust);
            }
            oracle.set_highlight_bg(true);
            rust.set_highlight_bg(true);
            oracle.set_highlight_win(true);
            rust.set_highlight_win(true);
            oracle.set_highlight_obj(3, true);
            rust.set_highlight_obj(3, true);
            oracle.set_highlight_color(0x0000_FF00);
            rust.set_highlight_color(0x0000_FF00);
            oracle.set_highlight_amount(amount);
            rust.set_highlight_amount(amount);
            let script = Script::full();
            run_script(&mut oracle, &mut rust, &script, 2);
        }
    }
}

#[test]
fn put_pixels_roundtrip() {
    let mut rng = Rng::new(0x1234_5678);
    let mut screen = vec![0u32; 240 * 144];
    for pixel in &mut screen {
        *pixel = (rng.next() & 0x00FF_FFFF) as u32;
    }
    let mut oracle = Oracle::new();
    let mut rust = RustRenderer::new();
    for stride in [160usize, 240] {
        oracle.put_pixels(stride, &screen);
        rust.put_pixels(stride, &screen);
        assert_eq!(oracle.frame(), rust.frame());
    }
}

fn empty_sgb_memory() -> SgbMemory {
    (
        [0u8; SGB_CHAR],
        [0u8; SGB_MAP],
        [0u8; SGB_PAL],
        [0u8; SGB_ATTR],
        [0u8; SGB_ATF],
    )
}

fn random_sgb_memory(rng: &mut Rng) -> SgbMemory {
    let mut memory = empty_sgb_memory();
    rng.fill(&mut memory.0);
    rng.fill(&mut memory.1);
    rng.fill(&mut memory.2);
    rng.fill(&mut memory.3);
    rng.fill(&mut memory.4);
    memory
}

#[test]
fn sgb_frames_and_borders() {
    for &(seed, borders) in &[(1u64, false), (2, false), (3, true), (4, true)] {
        let mut rng = Rng::new(0x5B6_0000 | seed);
        let palette: Vec<(i32, u16)> = (0..0x80)
            .map(|i| (i, (rng.next() & 0x7FFF) as u16))
            .collect();
        let mut oracle = Oracle::new();
        let mut rust = RustRenderer::new();
        let mut sgb = random_sgb_memory(&mut rng);
        // Border palettes live in map RAM at 0x800 + i * 2 and are copied to palette 0x40+i by
        // regenerateSGBBorder; keep them deterministic like the real default border.
        for i in 0..0x40usize {
            let value = (rng.next() & 0x7FFF) as u16;
            sgb.1[0x800 + i * 2] = value as u8;
            sgb.1[0x800 + i * 2 + 1] = (value >> 8) as u8;
        }
        oracle.set_sgb_memory(&sgb);
        rust.set_sgb_memory(&sgb);
        oracle.init(GbModel::SGB.0, false);
        rust.init(GbModel::SGB.0, false);
        for &(index, value) in &palette {
            oracle.write_palette(index, value);
            rust.write_palette(index, value);
        }
        let ops = [
            Op::Register(GB_REG_LCDC, 0xD1),
            Op::Register(GB_REG_SCX, 5),
            Op::Register(GB_REG_SCY, 6),
            Op::Register(GB_REG_WX, 25),
            Op::Register(GB_REG_WY, 35),
            Op::Register(GB_REG_BGP, 0xE4),
            Op::Register(GB_REG_OBP0, 0x1B),
            Op::Register(GB_REG_OBP1, 0x2D),
        ];
        for op in ops {
            apply(&[op], &mut oracle);
            apply(&[op], &mut rust);
        }
        // Index 0 with the LCD enabled re-enters `writePalette` for the aliased entries, and
        // re-renders the border when it is enabled.
        for (index, value) in [(0i32, 0x1234u16), (4, 0x2345), (8, 0x3456), (0x0C, 0x4567)] {
            oracle.write_palette(index, value);
            rust.write_palette(index, value);
        }
        for mode in [0i32, 1, 2, 3] {
            oracle.set_sgb_render_mode(mode);
            rust.set_sgb_render_mode(mode);
            if borders {
                oracle.enable_sgb_border(true);
                rust.enable_sgb_border(true);
            }
            oracle.write_palette(0, 0x0ABC);
            rust.write_palette(0, 0x0ABC);
            let script = Script::full();
            for (y, steps) in script.lines.iter().enumerate() {
                for step in steps {
                    oracle.draw_range(step.start_x, step.end_x, y as i32);
                    rust.draw_range(step.start_x, step.end_x, y as i32);
                }
                oracle.finish_scanline(y as i32);
                rust.finish_scanline(y as i32);
            }
            oracle.finish_frame();
            rust.finish_frame();
            assert_eq!(oracle.frame(), rust.frame(), "SGB frame mismatch");
        }
    }
}

#[test]
fn sgb_attribute_commands() {
    let mut rng = Rng::new(0xA77_1234);
    let mut oracle = Oracle::new();
    let mut rust = RustRenderer::new();
    oracle.init(GbModel::SGB.0, false);
    rust.init(GbModel::SGB.0, false);
    let memory = random_sgb_memory(&mut rng);
    oracle.set_sgb_memory(&memory);
    rust.set_sgb_memory(&memory);

    for round in 0..200u32 {
        let mut packet = [0u8; 128];
        rng.fill(&mut packet);
        let command = [4u8, 5, 6, 7, 10, 22, 12, 23][round as usize % 8];
        packet[0] = (command << 3) | ((rng.next() & 7) as u8);
        // Keep the attribute-file indices in range and vary the PAL_SET trigger bit.
        packet[1] = match command {
            10 => packet[1],
            22 => packet[1] & 0x3F,
            _ => packet[1],
        };
        packet[9] = if command == 10 {
            packet[9] | 0x80
        } else {
            packet[9]
        };
        oracle.write_sgb_packet(&packet);
        rust.write_sgb_packet(&packet);
        let expected = oracle.get_sgb_memory();
        let actual = rust.get_sgb_memory();
        let regions: [(&str, &[u8], &[u8]); 5] = [
            ("char", &expected.0, &actual.0),
            ("map", &expected.1, &actual.1),
            ("pal", &expected.2, &actual.2),
            ("attributes", &expected.3, &actual.3),
            ("atf", &expected.4, &actual.4),
        ];
        for (name, left, right) in regions {
            if left != right {
                let at = left.iter().zip(right).position(|(a, b)| a != b).unwrap();
                panic!(
                    "SGB {name} mismatch in round {round} (command {command}, header {}, packet {:?}, \n at {at}: C {:?} Rust {:?}, diffs {:?})",
                    packet[0],
                    &packet[..8],
                    &expected.3[at.saturating_sub(8)..(at + 8).min(expected.3.len())],
                    &actual.3[at.saturating_sub(8)..(at + 8).min(actual.3.len())],
                    left.iter()
                        .zip(right)
                        .enumerate()
                        .filter(|(_, (a, b))| a != b)
                        .map(|(i, _)| i)
                        .collect::<Vec<_>>()
                );
            }
        }
    }
}

#[test]
fn sgb_transfers() {
    let commands = [11u8, 19, 20, 21];
    for &command in &commands {
        for packet_byte in [0u8, 1, 0xFF] {
            let mut rng = Rng::new(0x7A_0000 | u64::from(command) << 8 | u64::from(packet_byte));
            let mut oracle = Oracle::new();
            let mut rust = RustRenderer::new();
            let memory = random_sgb_memory(&mut rng);
            oracle.set_sgb_memory(&memory);
            rust.set_sgb_memory(&memory);
            oracle.init(GbModel::SGB.0, false);
            rust.init(GbModel::SGB.0, false);
            oracle.write_register(GB_REG_LCDC, 0x91);
            rust.write_register(GB_REG_LCDC, 0x91);
            let mut packet = [0u8; 128];
            rng.fill(&mut packet);
            packet[0] = command << 3;
            packet[1] = packet_byte;
            oracle.write_sgb_packet(&packet);
            rust.write_sgb_packet(&packet);

            // `writeSGBPacket` resets the transfer counter; the first `finishFrame` moves it to
            // 1, so the *next* frame's `finishScanline` calls perform the actual transfer.
            for frame in 0..2 {
                for y in 0..144 {
                    oracle.draw_range(0, 160, y);
                    rust.draw_range(0, 160, y);
                    oracle.finish_scanline(y);
                    rust.finish_scanline(y);
                }
                oracle.finish_frame();
                rust.finish_frame();
                assert_eq!(oracle.frame(), rust.frame());
                assert_eq!(
                    oracle.get_sgb_memory(),
                    rust.get_sgb_memory(),
                    "SGB transfer mismatch for command {command} in frame {frame}"
                );
            }
        }
    }
}

#[test]
fn finish_frame_clears_with_lcd_off() {
    for &model in &[
        GbModel::DMG.0,
        GbModel::MGB.0,
        GbModel::CGB.0,
        GbModel::AGB.0,
    ] {
        let mut oracle = Oracle::new();
        let mut rust = RustRenderer::new();
        oracle.init(model, false);
        rust.init(model, false);
        let mut rng = Rng::new(0xC1EA_0000 | u64::from(model));
        let palette: Vec<(i32, u16)> = (0..64).map(|i| (i, (rng.next() & 0x7FFF) as u16)).collect();
        setup_machine(&mut oracle, &mut rust, &mut rng, &palette);
        for op in random_register_ops(&mut rng) {
            apply(&[op], &mut oracle);
            apply(&[op], &mut rust);
        }
        let script = Script::full();
        run_script(&mut oracle, &mut rust, &script, 1);
        oracle.write_register(GB_REG_LCDC, 0x00);
        rust.write_register(GB_REG_LCDC, 0x00);
        oracle.finish_frame();
        rust.finish_frame();
        assert_eq!(oracle.frame(), rust.frame());
    }
}
