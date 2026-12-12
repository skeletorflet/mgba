//! Layer placement: `GBA_LAYER_OBJ` offsets move every sprite, matching `_GBACoreAdjustVideoLayer`.

use gba_software_renderer::{Renderer, RendererHost};

const VRAM_SIZE: usize = 0x18000;
const PALETTE_WORDS: usize = 512;
const OAM_WORDS: usize = 512;
const BASE_TILE: usize = 0x1_0000;

struct Host {
    vram: Vec<u8>,
    palette: Vec<u16>,
    oam: Vec<u16>,
}

impl Host {
    fn sprite() -> Self {
        let mut host = Self {
            vram: vec![0; VRAM_SIZE],
            palette: vec![0; PALETTE_WORDS],
            oam: vec![0; OAM_WORDS],
        };
        // 8x8 4bpp OBJ tile 0 at the OBJ tile base: every pixel is palette index 1.
        host.vram[BASE_TILE..BASE_TILE + 32].fill(0x11);
        host.palette[0x101] = 0x001F; // OBJ palette bank 0, colour 1: red 5-6-5
        // OBJ 0 at (0, 0), 16-colour square, tile 0, palette bank 0.
        host.oam[0] = 0;
        host.oam[1] = 0;
        host.oam[2] = 0;
        host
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

fn render_first_row(offset: Option<(i32, i32)>) -> Vec<u32> {
    let host = Host::sprite();
    let mut renderer = Renderer::new();
    renderer.reset(&host);
    // Mode 0 with objects enabled; WINOUT must enable OBJ outside both hardware windows.
    renderer.write_video_register(0x000, 0x1000);
    renderer.write_video_register(0x04A, 0x1F);
    if let Some((x, y)) = offset {
        renderer.set_obj_offset(x, y);
    }
    renderer.draw_scanline(&host, 0);
    renderer.output_buffer[..16]
        .iter()
        .map(|pixel| pixel & 0x00FF_FFFF)
        .collect()
}

#[test]
fn obj_offset_shifts_sprites() {
    let unshifted = render_first_row(None);
    assert_eq!(unshifted[0], 0xFF, "sprite starts at x=0");
    assert_eq!(unshifted[7], 0xFF);
    assert_eq!(unshifted[8], 0, "sprite ends after eight pixels");

    let shifted = render_first_row(Some((5, 0)));
    assert_eq!(shifted[0], 0, "pixels left of the shifted sprite are backdrop");
    assert_eq!(shifted[4], 0);
    assert_eq!(shifted[5], 0xFF);
    assert_eq!(shifted[12], 0xFF);
    assert_eq!(shifted[13], 0);

    let negative = render_first_row(Some((-3, 0)));
    assert_eq!(negative[0], 0xFF);
    assert_eq!(negative[4], 0xFF);
    assert_eq!(negative[5], 0, "the negative offset clips the left edge");
}
