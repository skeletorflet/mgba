//! Register handling, scale changes and palette shadow behavior without a differential oracle.

mod support;

use gba_gl_renderer::renderer::{
    GBA_VIDEO_HORIZONTAL_PIXELS, GBA_VIDEO_VERTICAL_PIXELS, OPENGL_MAGIC,
};
use support::{Memory, TestContext, gl_lock};

#[test]
fn registers_scale_and_readback() {
    let _guard = gl_lock();
    let context = TestContext::new().expect("hidden GL context");
    let mut memory = Memory::new();
    memory.palette[0] = 0x7FFF; // white backdrop
    let mut renderer = gba_gl_renderer::Renderer::new(&context.gl, &memory).expect("renderer init");

    assert_eq!(renderer.renderer_id(), OPENGL_MAGIC);
    assert!(!renderer.is_es());

    // `GBAVideoGLRendererWriteVideoRegister` masks.
    assert_eq!(renderer.write_video_register(0x000, 0xFFFF), 0xFFF7);
    assert_eq!(renderer.write_video_register(0x008, 0xFFFF), 0xDFFF);
    assert_eq!(renderer.write_video_register(0x00A, 0xFFFF), 0xDFFF);
    assert_eq!(renderer.write_video_register(0x00C, 0xFFFF), 0xFFFF);
    assert_eq!(renderer.write_video_register(0x010, 0xFFFF), 0x01FF);
    assert_eq!(renderer.write_video_register(0x050, 0xFFFF), 0xFFFF);
    assert_eq!(renderer.write_video_register(0x052, 0xFFFF), 0x1F1F);
    assert_eq!(renderer.write_video_register(0x054, 0x0015), 0x0010);
    assert_eq!(renderer.write_video_register(0x054, 0x000F), 0x000F);
    assert_eq!(renderer.write_video_register(0x048, 0xFFFF), 0x3F3F);
    assert_eq!(renderer.write_video_register(0x04A, 0xFFFF), 0x3F3F);

    renderer.write_vram(0x17FFE);
    renderer.write_oam(0);
    renderer.write_palette(0x3FE, 0x1234);
    renderer.set_disable_bg(0, true);
    renderer.set_disable_bg(1, false);
    renderer.set_disable_obj(true);

    // Backdrop-only frame at scale 2.
    renderer.write_video_register(0x000, 0);
    renderer.write_video_register(0x050, 0);
    renderer.set_scale(2);
    assert_eq!(renderer.scale(), 2);
    renderer.set_scale(2);
    for y in 0..GBA_VIDEO_VERTICAL_PIXELS {
        renderer.draw_scanline(&memory, y);
    }
    renderer.finish_frame();
    let pixels = renderer.get_pixels().expect("readback");
    assert_eq!(
        pixels.len(),
        (GBA_VIDEO_HORIZONTAL_PIXELS * 2 * GBA_VIDEO_VERTICAL_PIXELS * 2 * 4) as usize
    );
    // Scale change reallocates every attachment; the palette/backdrop path still works.
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[0] > 240 && pixel[1] > 240 && pixel[2] > 240 && pixel[3] == 255)
    );

    // And back to scale 1 without panicking.
    renderer.set_scale(1);
    for y in 0..GBA_VIDEO_VERTICAL_PIXELS {
        renderer.draw_scanline(&memory, y);
    }
    renderer.finish_frame();
    assert_eq!(
        renderer.get_pixels().expect("readback").len(),
        (GBA_VIDEO_HORIZONTAL_PIXELS * GBA_VIDEO_VERTICAL_PIXELS * 4) as usize
    );
}
