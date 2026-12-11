//! Builds the C CLI debugger oracle as a standalone helper executable.
//!
//! Linking the C oracle into the Rust test binary would collide with the C
//! oracles that the `debugger-tools` and `gdb-stub` dependencies already link
//! (`mLog`, `CLIDebuggerCreate`, parser/symbols helpers). A separate process
//! keeps every C symbol out of the Rust link graph. The executable speaks a
//! tiny request/response protocol over stdin/stdout; see
//! `tests/support/oracle.c`.
//!
//! The scripting engine and the editline console are not part of the helper:
//! the former needs the full script bridge, the latter libedit. Their Rust
//! ports are covered by the Rust-only tests.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/debugger/cli-debugger.c",
        "src/debugger/parser.c",
        "src/debugger/symbols.c",
        "src/debugger/stack-trace.c",
        "src/util/string.c",
        "src/util/vector.c",
        "src/util/gbk-table.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/memory.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .define("ENABLE_VFS", None)
        .define("ENABLE_SCRIPTING", None)
        .define("ENABLE_DEBUGGERS", None)
        .flag_if_supported("/std:c11")
        .warnings(false);

    let compiler = build
        .try_get_compiler()
        .expect("a C compiler is required to build the CLI debugger oracle");
    let output_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let output = output_dir.join("cli_debugger_oracle");
    let executable = if cfg!(windows) {
        output.with_extension("exe")
    } else {
        output
    };

    let mut command = Command::new(compiler.path());
    command.current_dir(&output_dir);
    command.args(compiler.args());
    command.envs(compiler.get_envs());
    command.arg(manifest.join("tests/support/oracle.c"));
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        command.arg(path);
    }
    if compiler.is_like_msvc() {
        command.arg(format!("/Fe{}", executable.display()));
        command.arg("/link");
    } else {
        command.arg("-o").arg(&executable);
        command.arg("-lm");
    }
    let result = command.output().expect("run the C compiler");
    if !result.status.success() {
        panic!(
            "building the CLI debugger oracle failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
    assert!(executable.exists(), "oracle executable was not produced");

    println!(
        "cargo:rustc-env=CLI_DEBUGGER_ORACLE={}",
        executable.display()
    );
}
