//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//!
//! `gui-config.c` is compiled as its own archive because the C `mCoreConfigSave` call is
//! redirected to `oracle_config_save` for that translation unit only. The real `config.c`
//! keeps its own definition, so the capture does not disturb the rest of the C code.
//!
//! `gui-runner.c` is compiled but never referenced by the tests (the runner is checked
//! behaviorally against a fake core), so its unresolved emulator symbols are never linked
//! into the test binary. The two platform shims (`strcasestr` and `sys/time.h`) only exist
//! to make the desktop GUI sources build with MSVC.
//!
//! `remap.c` sizes its key-name table on the stack with the key source's runtime key count.
//! MSVC has no VLAs, so the oracle compiles a copy with a fixed maximum; every other line
//! comes from the C original.
//!
//! The GB color preset table from `src/gb/overrides.c` is generated into both the C oracle
//! and a Rust constant so the palette menu and the saved `gb.pal` values come from the same
//! source of truth.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");
    let support = manifest.join("tests/support");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/force_include.h");
    println!("cargo:rerun-if-changed=tests/support/png.h");
    println!("cargo:rerun-if-changed=tests/support/win32/sys/time.h");

    let remap_source = root.join("src/feature/gui/remap.c");
    println!("cargo:rerun-if-changed={}", remap_source.display());
    let remap_text = std::fs::read_to_string(&remap_source).expect("read remap.c");
    let remap_text = remap_text.replace(
        "const char* keyNames[keys->nKeys + 1];",
        "const char* keyNames[512];",
    );
    assert!(
        remap_text.contains("const char* keyNames[512];"),
        "remap.c VLA not found"
    );
    let remap = out.join("remap.c");
    std::fs::write(&remap, remap_text).expect("write remap.c");

    let presets = out.join("gb-presets.c");
    generate_gb_presets(
        &root.join("src/gb/overrides.c"),
        &presets,
        &out.join("gb_presets.rs"),
    );

    let sources = [
        // Units under test.
        "src/feature/gui/cheats.c",
        "src/feature/gui/gui-runner.c",
        // Cheat device and GBA code parsing, matching the Rust `cheats` dependency.
        "src/core/cheats.c",
        "src/gba/cheats.c",
        "src/gba/cheats/gameshark.c",
        "src/gba/cheats/codebreaker.c",
        "src/gba/cheats/parv3.c",
        // Input maps, configuration and the utilities they call.
        "src/core/input.c",
        "src/core/config.c",
        "src/util/configuration.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/formatting.c",
        "src/util/memory.c",
        "src/util/vector.c",
        "src/util/circle-buffer.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-file.c",
        "src/util/vfs/vfs-mem.c",
        "src/third-party/inih/ini.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .include(root.join("src/feature/gui"))
        .include(&support)
        .define("ENABLE_VFS", None)
        .define("ENABLE_VFS_FILE", None)
        .define("ENABLE_DIRECTORIES", None)
        .define("M_CORE_GBA", None)
        .define("M_CORE_GB", None)
        .define("USE_PNG", None)
        .define("BUILD_STATIC", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .file(support.join("oracle.c"))
        .file(&remap)
        .file(&presets);
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // `gui-runner.c` includes <sys/time.h>, which MSVC does not ship.
        build.include(support.join("win32"));
    }
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("mgba_gui_oracle");

    // `gui-config.c` redirects its save call through the oracle and needs the
    // `strcasestr` / `GBAIsBIOS` declarations MSVC does not provide.
    let mut config = cc::Build::new();
    config
        .include(&include)
        .include(root.join("src"))
        .include(root.join("src/feature/gui"))
        .include(&support)
        .define("ENABLE_VFS", None)
        .define("ENABLE_VFS_FILE", None)
        .define("ENABLE_DIRECTORIES", None)
        .define("M_CORE_GBA", None)
        .define("M_CORE_GB", None)
        .define("BUILD_STATIC", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .define("mCoreConfigSave", "oracle_config_save")
        .warnings(false)
        .file(root.join("src/feature/gui/gui-config.c"));
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        config.include(support.join("win32"));
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        config.flag(format!("/FI{}", support.join("force_include.h").display()));
    } else {
        config.flag("-include");
        config.flag(support.join("force_include.h"));
    }
    config.compile("mgba_gui_config_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // `vfs.c` uses shlwapi; config directories use shell32 and ole32.
        println!("cargo:rustc-link-lib=shlwapi");
        println!("cargo:rustc-link-lib=shell32");
        println!("cargo:rustc-link-lib=ole32");
    }
}

/// Extracts `_colorPresets` from `src/gb/overrides.c` into C and Rust tables.
fn generate_gb_presets(source: &Path, c_destination: &Path, rust_destination: &Path) {
    println!("cargo:rerun-if-changed={}", source.display());
    let text = std::fs::read_to_string(source).expect("read gb/overrides.c");

    let macro_start = text.find("#define PAL_ENTRY").expect("PAL_ENTRY");
    let macro_end = text
        .find("static const struct GBCartridgeOverride")
        .expect("GB cartridge overrides");
    let macros = &text[macro_start..macro_end];

    let table_start = text
        .find("static const struct GBColorPreset _colorPresets[] = {")
        .expect("GB color presets");
    let table_rest = &text[table_start..];
    let table_end = table_rest.find("\n};").expect("color preset end") + "\n};".len();
    let table = &text[table_start..table_start + table_end];

    let mut palettes = std::collections::HashMap::new();
    for line in macros.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("#define PAL") else {
            continue;
        };
        if rest.starts_with(' ') || rest.starts_with("ETTE") || rest.starts_with("_ENTRY") {
            continue;
        }
        let mut parts = rest.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or_default();
        let call = parts.next().unwrap_or_default().trim();
        let Ok(args) = call
            .strip_prefix("PAL_ENTRY(")
            .and_then(|call| call.strip_suffix(')'))
            .ok_or(())
        else {
            continue;
        };
        let values: Vec<u32> = args.split(',').filter_map(parse_number).collect();
        if values.len() == 4 {
            let values: [u32; 4] = values.try_into().unwrap();
            palettes.insert(
                format!("PAL{name}"),
                values.map(rgb5_to_rgb8).map(|value| value | 0xFF00_0000),
            );
        }
    }

    let mut entries = Vec::new();
    for line in table.lines() {
        let line = line.trim();
        let Some(start) = line.find('{') else {
            continue;
        };
        let line = line[start + 1..].trim();
        if !line.starts_with('"') {
            continue;
        }
        let Some(name_end) = line[1..].find('"') else {
            continue;
        };
        let name = &line[1..1 + name_end];
        let after = line[1 + name_end + 1..].trim();
        let after = after.strip_prefix(',').unwrap_or(after).trim();
        let after = after.strip_suffix("},").unwrap_or(after).trim();
        let after = after.trim_end_matches(',').trim();
        let colors = expand_preset(after, &palettes)
            .unwrap_or_else(|| panic!("unknown GB color preset expansion: {after}"));
        entries.push((name.to_string(), colors));
    }
    assert!(!entries.is_empty(), "no GB color presets generated");

    let c_table = table.replacen("_colorPresets", "_oracleColorPresets", 1);
    let c = format!(
        "/* Generated by build.rs from src/gb/overrides.c. */\n\
         #include <mgba/gb/interface.h>\n\
         #include <mgba-util/image.h>\n\
         \n{macros}\n{c_table}\n\
         size_t GBColorPresetList(const struct GBColorPreset** presets) {{\n\
         \t*presets = _oracleColorPresets;\n\
         \treturn sizeof(_oracleColorPresets) / sizeof(*_oracleColorPresets);\n\
         }}\n"
    );
    std::fs::write(c_destination, c).expect("write gb presets C");

    let mut rust = String::new();
    writeln!(
        rust,
        "/// `_colorPresets` from `src/gb/overrides.c`, generated by `build.rs`."
    )
    .unwrap();
    writeln!(
        rust,
        "pub(crate) static GB_COLOR_PRESETS: [(&str, [u32; 12]); {}] = [",
        entries.len()
    )
    .unwrap();
    for (name, colors) in &entries {
        write!(rust, "    ({name:?}, [").unwrap();
        for color in colors {
            write!(rust, "0x{color:08X}, ").unwrap();
        }
        rust.push_str("]),\n");
    }
    rust.push_str("];\n");
    std::fs::write(rust_destination, rust).expect("write gb presets Rust");
}

fn parse_number(text: &str) -> Option<u32> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        text.parse().ok()
    }
}

fn rgb5_to_rgb8(value: u32) -> u32 {
    ((value & 0x1F) << 19) | (((value >> 5) & 0x1F) << 11) | (((value >> 10) & 0x1F) << 3)
}

fn expand_preset(
    text: &str,
    palettes: &std::collections::HashMap<String, [u32; 4]>,
) -> Option<Vec<u32>> {
    let values = if let Some(args) = text
        .strip_prefix("UNIFORM_PAL(")
        .and_then(|args| args.strip_suffix(')'))
    {
        let numbers: Vec<u32> = args.split(',').filter_map(parse_number).collect();
        if numbers.len() != 4 {
            return None;
        }
        let numbers: [u32; 4] = numbers.try_into().ok()?;
        let entry = numbers.map(rgb5_to_rgb8).map(|value| value | 0xFF00_0000);
        entry.iter().copied().cycle().take(12).collect()
    } else if let Some(args) = text
        .strip_prefix("PALETTE(")
        .and_then(|args| args.strip_suffix(')'))
    {
        let mut values = Vec::new();
        for token in args.split(',') {
            let palette = palettes.get(&format!("PAL{}", token.trim()))?;
            values.extend_from_slice(palette);
        }
        values
    } else {
        let token = text
            .strip_prefix("SGB_PAL(")
            .and_then(|token| token.strip_suffix(')'))?;
        let palette = palettes.get(&format!("PAL{}", token.trim()))?;
        palette.iter().copied().cycle().take(12).collect()
    };
    (values.len() == 12).then_some(values)
}
