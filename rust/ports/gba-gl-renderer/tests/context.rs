mod support;

use support::TestContext;

#[test]
fn hidden_context_is_available() {
    let context = TestContext::new().expect("hidden GL context");
    let version = context.version();
    println!("GL_VERSION = {version}");
    let major = version
        .split('.')
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .unwrap_or(0);
    assert!(major >= 3, "unexpected GL version string: {version}");
}
