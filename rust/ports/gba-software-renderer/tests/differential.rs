//! Differential tests against the C renderer in `src/gba/renderers/`.
//!
//! Every case builds VRAM, palette RAM and OAM, drives both renderers through the same register
//! writes and scanline calls, and compares each completed scanline and the full 240x160 frame
//! bit for bit. Mid-frame register, VRAM, palette and OAM updates are part of the corpus, so the
//! dirty-scanline caching and enabled-background transition logic are exercised too.
//!
//! The C original has one reachable undefined-behaviour arm: a transformed sprite with the
//! mosaic attribute can extend its end condition past the scanline and write out of bounds.
//! `sanitize_oam` clears that combination from generated OAM; it is unreachable from valid
//! hardware state and cannot be compared bit for bit.

use std::ffi::c_void;
use std::ptr;

use gba_software_renderer::{
    GBA_VIDEO_HORIZONTAL_PIXELS, GBA_VIDEO_VERTICAL_PIXELS, Renderer, RendererHost, SOFTWARE_MAGIC,
    reg,
};

const VRAM_SIZE: usize = 0x18000;
const PALETTE_WORDS: usize = 512;
const OAM_WORDS: usize = 512;
const PIXELS: usize = GBA_VIDEO_HORIZONTAL_PIXELS * GBA_VIDEO_VERTICAL_PIXELS;

#[allow(dead_code)]
unsafe extern "C" {
    fn oracle_renderer_new() -> *mut c_void;
    fn oracle_renderer_free(handle: *mut c_void);
    fn oracle_renderer_init(handle: *mut c_void);
    fn oracle_renderer_reset(handle: *mut c_void);
    fn oracle_renderer_deinit(handle: *mut c_void);
    fn oracle_renderer_id(handle: *mut c_void) -> u32;
    fn oracle_load_state(handle: *mut c_void, state: *const c_void, size: usize) -> bool;
    fn oracle_save_state(handle: *mut c_void, state: *mut *mut c_void, size: *mut usize);
    fn oracle_write_register(handle: *mut c_void, address: u32, value: u16) -> u16;
    fn oracle_write_vram(handle: *mut c_void, address: u32);
    fn oracle_write_palette(handle: *mut c_void, address: u32, value: u16);
    fn oracle_write_oam(handle: *mut c_void, oam: u32);
    fn oracle_draw_scanline(handle: *mut c_void, y: i32);
    fn oracle_finish_frame(handle: *mut c_void);
    fn oracle_pixel_stride(handle: *mut c_void) -> usize;
    fn oracle_get_pixels(handle: *mut c_void, out: *mut u32);
    fn oracle_get_output_row(handle: *mut c_void, y: i32, out: *mut u32);
    fn oracle_put_pixels(handle: *mut c_void, stride: usize, pixels: *const u32);
    fn oracle_set_memory(
        handle: *mut c_void,
        vram: *const u8,
        vram_size: usize,
        palette: *const u16,
        palette_size: usize,
        oam: *const u16,
        oam_size: usize,
    );
    fn oracle_set_vram_byte(handle: *mut c_void, address: u32, value: u8);
    fn oracle_set_palette_word(handle: *mut c_void, index: u32, value: u16);
    fn oracle_set_oam_word(handle: *mut c_void, index: u32, value: u16);
    fn oracle_set_disable_bg(handle: *mut c_void, index: i32, value: bool);
    fn oracle_set_disable_obj(handle: *mut c_void, value: bool);
    fn oracle_set_disable_win(handle: *mut c_void, index: i32, value: bool);
    fn oracle_set_disable_objwin(handle: *mut c_void, value: bool);
    fn oracle_set_highlight_bg(handle: *mut c_void, index: i32, value: bool);
    fn oracle_set_highlight_obj(handle: *mut c_void, index: i32, value: bool);
    fn oracle_set_highlight_color(handle: *mut c_void, color: u32);
    fn oracle_set_highlight_amount(handle: *mut c_void, amount: u8);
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

    fn set_memory(&self, vram: &[u8], palette: &[u16], oam: &[u16]) {
        unsafe {
            oracle_set_memory(
                self.handle,
                vram.as_ptr(),
                vram.len(),
                palette.as_ptr(),
                palette.len(),
                oam.as_ptr(),
                oam.len(),
            );
        }
    }

    fn frame(&self) -> Vec<u32> {
        let mut pixels = vec![0u32; PIXELS];
        unsafe { oracle_get_pixels(self.handle, pixels.as_mut_ptr()) };
        pixels
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe {
            oracle_renderer_deinit(self.handle);
            oracle_renderer_free(self.handle);
        }
    }
}

struct Host {
    vram: Vec<u8>,
    palette: Vec<u16>,
    oam: Vec<u16>,
}

impl Host {
    fn new(vram: Vec<u8>, palette: Vec<u16>, oam: Vec<u16>) -> Self {
        Self { vram, palette, oam }
    }
}

impl RendererHost for Host {
    fn vram(&self) -> &[u8] {
        &self.vram
    }

    fn palette(&self) -> &[u16] {
        &self.palette
    }

    fn oam(&self) -> &[u16] {
        &self.oam
    }
}

#[derive(Clone, Copy)]
struct Options {
    disable_bg: [bool; 4],
    disable_obj: bool,
    disable_win: [bool; 2],
    disable_objwin: bool,
    highlight_bg: [bool; 4],
    highlight_obj: [bool; 128],
    highlight_color: u32,
    highlight_amount: u8,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            disable_bg: [false; 4],
            disable_obj: false,
            disable_win: [false; 2],
            disable_objwin: false,
            highlight_bg: [false; 4],
            highlight_obj: [false; 128],
            highlight_color: 0x00FF_FFFF,
            highlight_amount: 0,
        }
    }
}

#[derive(Clone)]
struct Case {
    vram: Vec<u8>,
    palette: Vec<u16>,
    oam: Vec<u16>,
    options: Options,
    writes: Vec<(u32, u16)>,
    palette_writes: Vec<(u32, u16)>,
    mid_regs: Vec<(i32, u32, u16)>,
    mid_vram: Vec<(i32, u32, u8)>,
    mid_palette: Vec<(i32, u32, u16)>,
    mid_oam: Vec<(i32, u32, u16)>,
    mid_highlight: Vec<(i32, u8)>,
    reset_at: Option<i32>,
}

impl Default for Case {
    fn default() -> Self {
        Self {
            vram: vec![0; VRAM_SIZE],
            palette: vec![0; PALETTE_WORDS],
            oam: vec![0; OAM_WORDS],
            options: Options::default(),
            writes: Vec::new(),
            palette_writes: Vec::new(),
            mid_regs: Vec::new(),
            mid_vram: Vec::new(),
            mid_palette: Vec::new(),
            mid_oam: Vec::new(),
            mid_highlight: Vec::new(),
            reset_at: None,
        }
    }
}

fn run_case(case: &Case) {
    let mut host = Host::new(case.vram.clone(), case.palette.clone(), case.oam.clone());
    let oracle = Oracle::new();
    oracle.set_memory(&case.vram, &case.palette, &case.oam);
    apply_options(&oracle, &case.options);

    let mut renderer = Renderer::new();
    renderer.disable_bg = case.options.disable_bg;
    renderer.disable_obj = case.options.disable_obj;
    renderer.disable_win = case.options.disable_win;
    renderer.disable_objwin = case.options.disable_objwin;
    renderer.highlight_bg = case.options.highlight_bg;
    renderer.highlight_obj = case.options.highlight_obj;
    renderer.highlight_color = case.options.highlight_color;
    renderer.highlight_amount = case.options.highlight_amount;
    renderer.init(&host);
    unsafe { oracle_renderer_init(oracle.handle) };

    assert_eq!(unsafe { oracle_renderer_id(oracle.handle) }, SOFTWARE_MAGIC);
    assert_eq!(renderer.renderer_id(), SOFTWARE_MAGIC);
    assert_eq!(
        unsafe { oracle_pixel_stride(oracle.handle) },
        renderer.get_pixels().0
    );
    assert!(!renderer.load_state(&[0; 4]));
    assert!(renderer.save_state().is_none());
    assert!(!unsafe { oracle_load_state(oracle.handle, ptr::null(), 0) });
    let mut state: *mut c_void = ptr::null_mut();
    let mut size = 0usize;
    unsafe { oracle_save_state(oracle.handle, &mut state, &mut size) };
    assert!(state.is_null());
    assert_eq!(size, 0);

    for &(address, value) in &case.writes {
        let c = unsafe { oracle_write_register(oracle.handle, address, value) };
        let rust = renderer.write_video_register(address, value);
        assert_eq!(c, rust, "register {address:#x} -> {value:#x}");
    }
    for &(address, value) in &case.palette_writes {
        unsafe { oracle_write_palette(oracle.handle, address, value) };
        renderer.write_palette(address, value);
    }

    let mut mid_regs = case.mid_regs.clone();
    mid_regs.sort_by_key(|event| event.0);
    let mut mid_vram = case.mid_vram.clone();
    mid_vram.sort_by_key(|event| event.0);
    let mut mid_palette = case.mid_palette.clone();
    mid_palette.sort_by_key(|event| event.0);
    let mut mid_oam = case.mid_oam.clone();
    mid_oam.sort_by_key(|event| event.0);
    let mut mid_highlight = case.mid_highlight.clone();
    mid_highlight.sort_by_key(|event| event.0);

    let mut reg_index = 0;
    let mut vram_index = 0;
    let mut palette_index = 0;
    let mut oam_index = 0;
    let mut highlight_index = 0;

    for y in 0..GBA_VIDEO_VERTICAL_PIXELS as i32 {
        if case.reset_at == Some(y) {
            unsafe { oracle_renderer_reset(oracle.handle) };
            renderer.reset(&host);
        }
        while reg_index < mid_regs.len() && mid_regs[reg_index].0 == y {
            let (_, address, value) = mid_regs[reg_index];
            let c = unsafe { oracle_write_register(oracle.handle, address, value) };
            let rust = renderer.write_video_register(address, value);
            assert_eq!(c, rust);
            reg_index += 1;
        }
        while vram_index < mid_vram.len() && mid_vram[vram_index].0 == y {
            let (_, address, value) = mid_vram[vram_index];
            host.vram[address as usize] = value;
            unsafe { oracle_set_vram_byte(oracle.handle, address, value) };
            unsafe { oracle_write_vram(oracle.handle, address) };
            renderer.write_vram(address);
            vram_index += 1;
        }
        while palette_index < mid_palette.len() && mid_palette[palette_index].0 == y {
            let (_, address, value) = mid_palette[palette_index];
            host.palette[(address >> 1) as usize] = value;
            unsafe { oracle_set_palette_word(oracle.handle, address >> 1, value) };
            unsafe { oracle_write_palette(oracle.handle, address, value) };
            renderer.write_palette(address, value);
            palette_index += 1;
        }
        while oam_index < mid_oam.len() && mid_oam[oam_index].0 == y {
            let (_, index, value) = mid_oam[oam_index];
            host.oam[index as usize] = value;
            unsafe { oracle_set_oam_word(oracle.handle, index, value) };
            unsafe { oracle_write_oam(oracle.handle, index) };
            renderer.write_oam(index);
            oam_index += 1;
        }
        while highlight_index < mid_highlight.len() && mid_highlight[highlight_index].0 == y {
            let (_, value) = mid_highlight[highlight_index];
            renderer.highlight_amount = value;
            unsafe { oracle_set_highlight_amount(oracle.handle, value) };
            highlight_index += 1;
        }
        unsafe { oracle_draw_scanline(oracle.handle, y) };
        renderer.draw_scanline(&host, y);

        let mut c_row = [0u32; GBA_VIDEO_HORIZONTAL_PIXELS];
        unsafe { oracle_get_output_row(oracle.handle, y, c_row.as_mut_ptr()) };
        let row_start = y as usize * GBA_VIDEO_HORIZONTAL_PIXELS;
        let rust_row = &renderer.get_pixels().1[row_start..row_start + GBA_VIDEO_HORIZONTAL_PIXELS];
        if c_row.as_slice() != rust_row {
            let x = c_row
                .iter()
                .zip(rust_row)
                .position(|(a, b)| a != b)
                .unwrap();
            panic!(
                "scanline {y} pixel {x}: C {:#010x} vs Rust {:#010x}",
                c_row[x], rust_row[x]
            );
        }
    }

    unsafe { oracle_finish_frame(oracle.handle) };
    renderer.finish_frame();

    let c_pixels = oracle.frame();
    let (stride, rust_pixels) = renderer.get_pixels();
    assert_eq!(stride, GBA_VIDEO_HORIZONTAL_PIXELS);
    assert_eq!(rust_pixels.len(), PIXELS);
    assert!(c_pixels == rust_pixels, "frame buffers differ");

    let mut copied = vec![0u32; PIXELS];
    unsafe { oracle_put_pixels(oracle.handle, stride, c_pixels.as_ptr()) };
    renderer.put_pixels(stride, &c_pixels);
    unsafe { oracle_get_pixels(oracle.handle, copied.as_mut_ptr()) };
    assert_eq!(copied, renderer.get_pixels().1);
}

fn apply_options(oracle: &Oracle, options: &Options) {
    unsafe {
        for i in 0..4 {
            oracle_set_disable_bg(oracle.handle, i as i32, options.disable_bg[i]);
            oracle_set_highlight_bg(oracle.handle, i as i32, options.highlight_bg[i]);
        }
        oracle_set_disable_obj(oracle.handle, options.disable_obj);
        for (i, flag) in options.disable_win.iter().enumerate() {
            oracle_set_disable_win(oracle.handle, i as i32, *flag);
        }
        oracle_set_disable_objwin(oracle.handle, options.disable_objwin);
        for (i, flag) in options.highlight_obj.iter().enumerate() {
            oracle_set_highlight_obj(oracle.handle, i as i32, *flag);
        }
        oracle_set_highlight_color(oracle.handle, options.highlight_color);
        oracle_set_highlight_amount(oracle.handle, options.highlight_amount);
    }
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 16) as u32
    }

    fn range(&mut self, limit: u32) -> u32 {
        self.next() % limit
    }

    fn bool(&mut self, percent: u32) -> bool {
        self.range(100) < percent
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }

    fn words(&mut self, len: usize) -> Vec<u16> {
        (0..len).map(|_| self.next() as u16).collect()
    }
}

/// The C renderer extends the end condition of a transformed, mosaic sprite beyond the
/// scanline and writes out of bounds; that undefined-behaviour combination is unreachable from
/// valid hardware state, so it is excluded from generated OAM.
fn sanitize_oam(oam: &mut [u16]) {
    for i in 0..128 {
        let a = oam[i * 4];
        if a & 0x0100 != 0 && a & 0x1000 != 0 {
            oam[i * 4] = a & !0x1000;
        }
    }
}

fn random_options(rng: &mut Rng) -> Options {
    let mut options = Options::default();
    for i in 0..4 {
        options.disable_bg[i] = rng.bool(4);
        options.highlight_bg[i] = rng.bool(10);
    }
    options.disable_obj = rng.bool(4);
    for flag in &mut options.disable_win {
        *flag = rng.bool(4);
    }
    options.disable_objwin = rng.bool(4);
    for flag in &mut options.highlight_obj {
        *flag = rng.bool(10);
    }
    options.highlight_color = rng.next();
    options.highlight_amount = if rng.bool(25) { rng.next() as u8 } else { 0 };
    options
}

fn dispcnt_value(rng: &mut Rng, mode: u8) -> u16 {
    let mut value = u16::from(mode);
    if rng.bool(20) {
        value |= 0x10; // frame select
    }
    if rng.bool(10) {
        value |= 0x20; // hblank interval free
    }
    if rng.bool(50) {
        value |= 0x40; // OBJ character mapping
    }
    if rng.bool(4) {
        value |= 0x80; // forced blank
    }
    for i in 0..4 {
        if rng.bool(70) {
            value |= 0x0100 << i;
        }
    }
    if rng.bool(70) {
        value |= 0x1000;
    }
    if rng.bool(40) {
        value |= 0x2000;
    }
    if rng.bool(40) {
        value |= 0x4000;
    }
    if rng.bool(40) {
        value |= 0x8000;
    }
    if rng.bool(10) {
        value |= 0x0008; // CGB bit, masked off by the renderer
    }
    value
}

fn push_video_writes(case: &mut Case, rng: &mut Rng, mode: u8) {
    let writes = &mut case.writes;
    writes.push((reg::REG_MOSAIC, rng.next() as u16));
    writes.push((reg::REG_WININ, rng.next() as u16));
    writes.push((reg::REG_WINOUT, rng.next() as u16));
    writes.push((reg::REG_WIN0H, rng.next() as u16));
    writes.push((reg::REG_WIN1H, rng.next() as u16));
    writes.push((reg::REG_WIN0V, rng.next() as u16));
    writes.push((reg::REG_WIN1V, rng.next() as u16));
    writes.push((reg::REG_BLDCNT, rng.next() as u16));
    writes.push((reg::REG_BLDALPHA, rng.next() as u16));
    writes.push((reg::REG_BLDY, rng.next() as u16));

    for i in 0..4u32 {
        let base = [
            reg::REG_BG0CNT,
            reg::REG_BG1CNT,
            reg::REG_BG2CNT,
            reg::REG_BG3CNT,
        ][i as usize];
        writes.push((base, rng.next() as u16));
        writes.push((reg::REG_BG0HOFS + i * 4, rng.next() as u16));
        writes.push((reg::REG_BG0VOFS + i * 4, rng.next() as u16));
    }
    for base in [
        reg::REG_BG2PA,
        reg::REG_BG2PB,
        reg::REG_BG2PC,
        reg::REG_BG2PD,
        reg::REG_BG2X_LO,
        reg::REG_BG2X_HI,
        reg::REG_BG2Y_LO,
        reg::REG_BG2Y_HI,
        reg::REG_BG3PA,
        reg::REG_BG3PB,
        reg::REG_BG3PC,
        reg::REG_BG3PD,
        reg::REG_BG3X_LO,
        reg::REG_BG3X_HI,
        reg::REG_BG3Y_LO,
        reg::REG_BG3Y_HI,
    ] {
        writes.push((base, rng.next() as u16));
    }
    writes.push((reg::REG_STEREOCNT, rng.next() as u16));
    writes.push((reg::REG_DISPCNT, dispcnt_value(rng, mode)));
}

fn random_case(seed: u64, mode: u8) -> Case {
    let mut rng = Rng::new(seed);
    let mut case = Case {
        vram: rng.bytes(VRAM_SIZE),
        palette: rng.words(PALETTE_WORDS),
        oam: rng.words(OAM_WORDS),
        ..Case::default()
    };
    sanitize_oam(&mut case.oam);
    case.options = random_options(&mut rng);
    push_video_writes(&mut case, &mut rng, mode);

    if rng.bool(30) {
        for _ in 0..rng.range(4) {
            let address = rng.range(1024) & !1;
            case.palette_writes.push((address, rng.next() as u16));
        }
    }
    for _ in 0..rng.range(6) {
        let address = random_video_register(&mut rng);
        case.mid_regs
            .push((rng.range(160) as i32, address, rng.next() as u16));
    }
    for _ in 0..rng.range(4) {
        let address = rng.range(VRAM_SIZE as u32);
        case.mid_vram
            .push((rng.range(160) as i32, address, rng.next() as u8));
    }
    for _ in 0..rng.range(4) {
        let address = rng.range(1024) & !1;
        case.mid_palette
            .push((rng.range(160) as i32, address, rng.next() as u16));
    }
    for _ in 0..rng.range(3) {
        let index = rng.range(OAM_WORDS as u32);
        case.mid_oam
            .push((rng.range(160) as i32, index, rng.next() as u16));
    }
    if rng.bool(15) {
        case.mid_highlight
            .push((rng.range(160) as i32, rng.next() as u8));
    }
    if rng.bool(5) {
        case.reset_at = Some(rng.range(160) as i32);
    }
    case
}

fn random_video_register(rng: &mut Rng) -> u32 {
    const REGISTERS: [u32; 32] = [
        reg::REG_DISPCNT,
        reg::REG_STEREOCNT,
        reg::REG_BG0CNT,
        reg::REG_BG1CNT,
        reg::REG_BG2CNT,
        reg::REG_BG3CNT,
        reg::REG_BG0HOFS,
        reg::REG_BG0VOFS,
        reg::REG_BG1HOFS,
        reg::REG_BG1VOFS,
        reg::REG_BG2HOFS,
        reg::REG_BG2VOFS,
        reg::REG_BG3HOFS,
        reg::REG_BG3VOFS,
        reg::REG_BG2PA,
        reg::REG_BG2PB,
        reg::REG_BG2PC,
        reg::REG_BG2PD,
        reg::REG_BG2X_LO,
        reg::REG_BG2X_HI,
        reg::REG_BG2Y_LO,
        reg::REG_BG2Y_HI,
        reg::REG_BG3PA,
        reg::REG_BG3PB,
        reg::REG_BG3PC,
        reg::REG_BG3PD,
        reg::REG_BG3X_LO,
        reg::REG_BG3X_HI,
        reg::REG_BG3Y_LO,
        reg::REG_BG3Y_HI,
        reg::REG_BLDCNT,
        reg::REG_BLDY,
    ];
    REGISTERS[rng.range(REGISTERS.len() as u32) as usize]
}

fn put_obj(oam: &mut [u16], index: usize, a: u16, b: u16, c: u16) {
    oam[index * 4] = a;
    oam[index * 4 + 1] = b;
    oam[index * 4 + 2] = c;
    oam[index * 4 + 3] = 0;
}

/// `struct GBAOAMMatrix`: `a`, `b`, `c`, `d` sit at halfword offsets 3, 7, 11 and 15.
fn put_matrix(oam: &mut [u16], index: usize, pa: i16, pb: i16, pc: i16, pd: i16) {
    let base = index * 16;
    oam[base + 3] = pa as u16;
    oam[base + 7] = pb as u16;
    oam[base + 11] = pc as u16;
    oam[base + 15] = pd as u16;
}

fn trig(angle: i32) -> (i32, i32) {
    // 16-step sine/cosine tables (256 = 1.0), enough to vary sprite matrices.
    const SIN: [i32; 16] = [
        0, 98, 181, 236, 256, 236, 181, 98, 0, -98, -181, -236, -256, -236, -181, -98,
    ];
    const COS: [i32; 16] = [
        256, 236, 181, 98, 0, -98, -181, -236, -256, -236, -181, -98, 0, 98, 181, 236,
    ];
    let index = ((angle & 0xFF) / 16) as usize;
    (SIN[index], COS[index])
}

fn sprite_case(seed: u64, mode: u8) -> Case {
    let mut rng = Rng::new(seed);
    let mut case = Case {
        vram: rng.bytes(VRAM_SIZE),
        palette: rng.words(PALETTE_WORDS),
        oam: vec![0x0200; OAM_WORDS],
        ..Case::default()
    };
    for i in 0..128 {
        put_obj(&mut case.oam, i, 0x0200, 0, 0);
    }

    for i in 0..64 {
        let transformed = rng.bool(60);
        let double = rng.bool(30);
        let object_mode = [0u16, 1, 2, 2, 0, 1, 3][rng.range(7) as usize];
        let wide = rng.bool(40);
        let mosaic = rng.bool(25);
        let shape = rng.range(3) as u16;
        let size = rng.range(4) as u16;
        let y = if rng.bool(80) {
            rng.range(200) as u8
        } else {
            rng.next() as u8
        };
        let x = rng.range(280) as u16;
        let tile = rng.range(1024) as u16;
        let priority = rng.range(4) as u16;
        let palette = rng.range(16) as u16;
        let mat_index = rng.range(32) as u16;
        let hflip = rng.bool(50);
        let vflip = rng.bool(50);

        let mut a = u16::from(y);
        if transformed {
            a |= 0x0100;
            if double {
                a |= 0x0200;
            }
        }
        a |= object_mode << 10;
        if mosaic {
            a |= 0x1000;
        }
        if wide {
            a |= 0x2000;
        }
        a |= shape << 14;

        let mut b = (x & 0x1FF) | (mat_index << 9);
        if !transformed {
            if hflip {
                b |= 0x1000;
            }
            if vflip {
                b |= 0x2000;
            }
        }
        b |= size << 14;

        let c = tile | (priority << 10) | (palette << 12);
        put_obj(&mut case.oam, i, a, b, c);

        if transformed {
            let (pa, pb, pc, pd) = if rng.bool(50) {
                let angle = rng.range(256) as i32;
                let scale = match rng.range(4) {
                    0 => 256,
                    1 => 128,
                    2 => 384,
                    _ => rng.range(512) as i32,
                };
                let (sin, cos) = trig(angle);
                (
                    (cos * scale / 256) as i16,
                    (-sin * scale / 256) as i16,
                    (sin * scale / 256) as i16,
                    (cos * scale / 256) as i16,
                )
            } else {
                (
                    rng.next() as i16,
                    rng.next() as i16,
                    rng.next() as i16,
                    rng.next() as i16,
                )
            };
            put_matrix(&mut case.oam, mat_index as usize, pa, pb, pc, pd);
        }
    }

    sanitize_oam(&mut case.oam);
    push_video_writes(&mut case, &mut rng, mode);
    // Ensure sprites are visible and a text background is underneath them.
    let dispcnt = dispcnt_value(&mut rng, mode) | 0x1000 | 0x0100;
    case.writes.push((reg::REG_DISPCNT, dispcnt));
    case.writes.push((reg::REG_BG0CNT, rng.next() as u16 & 0xC3FF));
    case
}

fn window_case(seed: u64, mode: u8) -> Case {
    let mut rng = Rng::new(seed);
    let mut case = Case {
        vram: rng.bytes(VRAM_SIZE),
        palette: rng.words(PALETTE_WORDS),
        oam: rng.words(OAM_WORDS),
        ..Case::default()
    };
    sanitize_oam(&mut case.oam);
    case.options = random_options(&mut rng);
    push_video_writes(&mut case, &mut rng, mode);
    // Force windows and a blend effect on.
    case.writes
        .push((reg::REG_WIN0H, ((rng.range(240) << 8) | rng.range(240)) as u16));
    case.writes
        .push((reg::REG_WIN1H, ((rng.range(240) << 8) | rng.range(240)) as u16));
    case.writes
        .push((reg::REG_WIN0V, ((rng.range(160) << 8) | rng.range(160)) as u16));
    case.writes
        .push((reg::REG_WIN1V, ((rng.range(160) << 8) | rng.range(160)) as u16));
    case.writes.push((reg::REG_WININ, 0x3F3F));
    case.writes.push((reg::REG_WINOUT, rng.next() as u16));
    case.writes.push((reg::REG_BLDCNT, rng.next() as u16));
    case.writes.push((reg::REG_BLDALPHA, rng.next() as u16));
    case.writes.push((reg::REG_BLDY, rng.range(0x11) as u16));
    case.writes.push((
        reg::REG_DISPCNT,
        dispcnt_value(&mut rng, mode) | 0xE000 | 0x1000,
    ));
    case
}

#[test]
fn all_modes_random_frames() {
    for (seed, mode) in (0..6).flat_map(|mode| (0..24).map(move |seed| (seed, mode))) {
        let case = random_case(0x1000 + seed as u64 * 31 + mode as u64, mode);
        run_case(&case);
    }
}

#[test]
fn affine_backgrounds_with_mosaic_and_overflow() {
    for seed in 0..24u64 {
        for mode in [1u8, 2, 3, 4, 5] {
            let mut case = random_case(0x2000 + seed * 7 + u64::from(mode), mode);
            let mut rng = Rng::new(seed + u64::from(mode) * 100);
            case.writes.push((reg::REG_MOSAIC, rng.next() as u16));
            for i in 0..4u32 {
                let cnt = match i {
                    2 | 3 => 0x0400 | (rng.next() as u16 & 0x3FBF),
                    _ => rng.next() as u16,
                };
                case.writes.push((
                    [
                        reg::REG_BG0CNT,
                        reg::REG_BG1CNT,
                        reg::REG_BG2CNT,
                        reg::REG_BG3CNT,
                    ][i as usize],
                    cnt,
                ));
            }
            for base in [
                reg::REG_BG2PA,
                reg::REG_BG2PB,
                reg::REG_BG2PC,
                reg::REG_BG2PD,
                reg::REG_BG2X_HI,
                reg::REG_BG2Y_HI,
                reg::REG_BG3PA,
                reg::REG_BG3PB,
                reg::REG_BG3PC,
                reg::REG_BG3PD,
                reg::REG_BG3X_HI,
                reg::REG_BG3Y_HI,
            ] {
                case.writes.push((base, rng.next() as u16));
            }
            let dispcnt = dispcnt_value(&mut rng, mode) | 0x0F00;
            case.writes.push((reg::REG_DISPCNT, dispcnt));
            run_case(&case);
        }
    }
}

#[test]
fn sprite_variants() {
    for seed in 0..40u64 {
        run_case(&sprite_case(0x3000 + seed, 0));
        run_case(&sprite_case(0x4000 + seed, 1));
    }
}

#[test]
fn windows_and_blending() {
    for seed in 0..40u64 {
        for mode in [0u8, 1, 2, 3, 4, 5] {
            run_case(&window_case(0x5000 + seed * 11 + u64::from(mode), mode));
        }
    }
}

#[test]
fn reset_scanline_and_palette_isolation() {
    for seed in 0..16u64 {
        let mut case = random_case(0x6000 + seed, 0);
        case.reset_at = Some((seed as i32 * 9) % 160);
        case.mid_highlight.push((40, (seed as u8) << 4));
        run_case(&case);
    }
}

#[test]
fn oam_cleanup_boundaries() {
    let mut case = Case::default();
    let mut rng = Rng::new(0x7777);
    case.vram = rng.bytes(VRAM_SIZE);
    case.palette = rng.words(PALETTE_WORDS);
    case.oam = vec![0x0200; OAM_WORDS];
    let mut index = 0;
    for shape in 0..3u16 {
        for size in 0..4u16 {
            for (y, x) in [
                (0u8, 0u16),
                (159, 239),
                (160, 240),
                (219, 300),
                (255, 511),
                (8, 256),
            ] {
                let a = u16::from(y) | (shape << 14) | if rng.bool(30) { 0x0100 } else { 0 };
                let b = (x & 0x1FF) | (size << 14);
                put_obj(&mut case.oam, index, a, b, rng.next() as u16 & 0x3FF);
                index += 1;
            }
        }
    }
    sanitize_oam(&mut case.oam);
    push_video_writes(&mut case, &mut rng, 0);
    case.writes
        .push((reg::REG_DISPCNT, 0x1140 | 0x0100 | 0x1000));
    run_case(&case);
}

#[test]
fn put_pixels_roundtrip() {
    let mut rng = Rng::new(0x9999);
    let host = Host::new(
        rng.bytes(VRAM_SIZE),
        rng.words(PALETTE_WORDS),
        rng.words(OAM_WORDS),
    );
    let mut renderer = Renderer::new();
    renderer.init(&host);
    let source: Vec<u32> = (0..PIXELS)
        .map(|i| (i as u32).wrapping_mul(0x0101_0101))
        .collect();
    renderer.put_pixels(GBA_VIDEO_HORIZONTAL_PIXELS, &source);
    assert_eq!(renderer.get_pixels().1, &source[..]);
}
