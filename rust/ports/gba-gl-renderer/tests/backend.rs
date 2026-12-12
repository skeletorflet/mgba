//! Shader compilation, texture upload and framebuffer readback through the backend port.

mod support;

use gba_gl_renderer::{
    Backend, Ctx, GlInfo, Rectangle, Shader, ShaderConfig, VIDEO_LAYER_BACKGROUND,
    VIDEO_LAYER_IMAGE,
};
use support::{TestContext, gl_lock};

#[test]
fn backend_compiles_and_composites() {
    let _guard = gl_lock();
    let context = TestContext::new().expect("hidden GL context");
    let mut backend = Backend::new(&context.gl).expect("backend init");
    assert!(!backend.info().is_es, "desktop context expected");
    assert!(backend.info().major >= 3);

    backend.set_layer_dimensions(
        VIDEO_LAYER_IMAGE,
        Rectangle {
            x: 0,
            y: 0,
            width: 240,
            height: 160,
        },
    );
    let mut union = Rectangle {
        x: 0,
        y: 0,
        width: 320,
        height: 240,
    };
    union.union(&Rectangle {
        x: 0,
        y: 0,
        width: 240,
        height: 160,
    });
    assert_eq!(
        union,
        Rectangle {
            x: 0,
            y: 0,
            width: 320,
            height: 240,
        }
    );
    assert_eq!(backend.frame_size(), (240, 160));
    assert_eq!(
        backend.layer_dimensions(VIDEO_LAYER_IMAGE),
        Rectangle {
            x: 0,
            y: 0,
            width: 240,
            height: 160,
        }
    );

    backend.set_image_size(VIDEO_LAYER_IMAGE, 240, 160);
    assert_eq!(backend.image_size(VIDEO_LAYER_IMAGE), (240, 160));
    assert_eq!(backend.image_size(VIDEO_LAYER_BACKGROUND), (0, 0));

    backend.use_framebuffer();
    backend.resized(240, 160, 0, 0);
    let mut image = vec![0u8; 240 * 160 * 4];
    for pixel in image.as_chunks_mut::<4>().0 {
        *pixel = [10, 200, 30, 255];
    }
    backend.set_image(VIDEO_LAYER_IMAGE, &image);
    backend.draw_frame();
    let output = backend.read_pixels(240, 160).expect("readback");
    assert_eq!(output.len(), 240 * 160 * 4);
    for (index, pixel) in output.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(pixel[3], 255, "alpha at pixel {index}");
        assert!(
            (i32::from(pixel[0]) - 10).abs() <= 2
                && (i32::from(pixel[1]) - 200).abs() <= 2
                && (i32::from(pixel[2]) - 30).abs() <= 2,
            "pixel {index} = {pixel:?}"
        );
    }

    // The layer texture is owned by the backend and must survive repeated draws.
    backend.clear();
    backend.draw_frame();
    let output = backend.read_pixels(240, 160).expect("second readback");
    assert!(
        output
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[3] == 255)
    );

    // The renderer-style shader helpers and the backend share the same context; a fresh backend
    // on the same context catches leaked/deleted object reuse.
    // Shader compilation failures are reported with the driver log instead of being swallowed.
    let ctx = Ctx::new(&context.gl);
    let info = GlInfo::load(&ctx);
    let vbo = ctx.gen_buffer("test vertex buffer").expect("test buffer");
    let result = Shader::new(
        &ctx,
        &info,
        vbo,
        ShaderConfig {
            fragment: Some("void main() { this is not glsl }"),
            width: 1,
            height: 1,
            ..ShaderConfig::default()
        },
    );
    let error = result.err().expect("invalid shader must fail");
    assert_eq!(error.context, "shader program");
    assert!(!error.details.is_empty(), "driver log expected: {error}");
    ctx.delete_buffer(vbo);

    let mut second = Backend::new(&context.gl).expect("second backend");
    second.set_layer_dimensions(
        VIDEO_LAYER_IMAGE,
        Rectangle {
            x: 0,
            y: 0,
            width: 240,
            height: 160,
        },
    );
}
