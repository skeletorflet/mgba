//! Layer placement: `GBA_LAYER_OBJ` offsets move every sprite in the GL renderer.

mod support;

use gba_gl_renderer::renderer::GBA_VIDEO_VERTICAL_PIXELS;
use support::{Memory, TestContext, gl_lock};

#[test]
fn obj_offset_shifts_sprites() {
    let _guard = gl_lock();
    let context = TestContext::new().expect("hidden GL context");
    let mut memory = Memory::new();
    for address in (0x1_0000..0x1_0020).step_by(2) {
        memory.vram16(address, 0x1111);
    }
    memory.palette[0x101] = 0x001F; // OBJ palette bank 0, colour 1: red 5-6-5
    memory.oam_obj(0, 0, 0, 0); // OBJ 0 at (0, 0), tile 0

    let mut renderer = gba_gl_renderer::Renderer::new(&context.gl, &memory).expect("renderer");
    renderer.write_video_register(0x000, 0x1000); // mode 0, objects only
    renderer.write_video_register(0x04A, 0x1F); // WINOUT enables OBJ outside both windows
    renderer.set_obj_offset(5, 0);
    for y in 0..GBA_VIDEO_VERTICAL_PIXELS {
        renderer.draw_scanline(&memory, y);
    }
    renderer.finish_frame();
    let pixels = renderer.get_pixels().expect("read back");
    let at = |x: usize| {
        let offset = x * 4;
        [pixels[offset], pixels[offset + 1], pixels[offset + 2]]
    };
    assert_eq!(at(0), [0, 0, 0], "backdrop left of the shifted sprite");
    assert_eq!(at(4), [0, 0, 0]);
    let red = at(5);
    assert!(
        red[0] > 200 && red[1] < 40 && red[2] < 40,
        "sprite at x=5: {red:?}"
    );
    assert_eq!(at(12), red);
    assert_eq!(at(13), [0, 0, 0]);
}
