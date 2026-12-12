mod support;

use gba_gl_renderer::renderer::{GBA_VIDEO_HORIZONTAL_PIXELS, GBA_VIDEO_VERTICAL_PIXELS};
use support::{Memory, TestContext, gl_lock};

#[test]
fn renders_a_static_frame() {
    let _guard = gl_lock();
    let context = TestContext::new().expect("hidden GL context");
    let mut memory = Memory::new();
    // Backdrop palette entry 0 is red 5-6-5 (red = 31).
    memory.palette[0] = 0x001F;
    let mut renderer = gba_gl_renderer::Renderer::new(&context.gl, &memory).expect("renderer");
    renderer.write_video_register(0x000, 0); // mode 0, no backgrounds
    for y in 0..GBA_VIDEO_VERTICAL_PIXELS {
        renderer.draw_scanline(&memory, y);
    }
    renderer.finish_frame();
    let pixels = renderer.get_pixels().expect("read back");
    let width = GBA_VIDEO_HORIZONTAL_PIXELS as usize;
    let height = GBA_VIDEO_VERTICAL_PIXELS as usize;
    assert_eq!(pixels.len(), width * height * 4);
    let first = [pixels[0], pixels[1], pixels[2], pixels[3]];
    println!("first pixel {first:?}");
    for y in 0..height {
        for x in 0..width {
            let offset = (y * width + x) * 4;
            assert!(
                pixels[offset] > 200 && pixels[offset + 1] < 40 && pixels[offset + 2] < 40,
                "pixel ({x},{y}) = {:?}",
                &pixels[offset..offset + 4]
            );
        }
    }
}
