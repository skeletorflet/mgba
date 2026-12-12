# mGBA → Rust (Windows), estado del port

Fork `skeletorflet/mgba`. Objetivo: **Windows x86_64, GBA + GB + GBC, emulador y frontend en Rust**.
El core C se ha portado módulo a módulo, cada uno verificado contra el original.

Decisiones de arquitectura en [`rust/DECISIONS.md`](rust/DECISIONS.md).

## Estado actual

El emulador, el debugger, scripting y la capa `feature` están portados. El producto es
[`rust/mgba-pure`](rust/mgba-pure/README.md), un binario Rust que **no enlaza el core C**:
GB/GBC y GBA, píxeles reales, audio, ventana, savestates, rewind, cheats, Lua y debugger.

| Área | Estado |
| --- | --- |
| `src/util/` | portado (`mgba-util` + crates de utilidades) |
| `src/core/` | portado (timing, config, log, input, serialize, cheats, thread, sync, rewind, library, scripting) |
| `src/gba/` + `src/arm/` | portado (CPU ARM/Thumb, bus, IO, DMA, timers, vídeo, audio, SIO, savedata, BIOS, cheats, overrides, serialize, renderers software y OpenGL) |
| `src/gb/` + `src/sm83/` | portado (CPU, memoria, MBCs, IO, audio, vídeo, SGB, overrides, serialize, renderer software) |
| `src/debugger/` | portado (parser, símbolos, stack traces, access log, GDB stub, CLI debugger) |
| `src/feature/` | portado (commandline, updater, video-log, proxy, GUI config/runner/cheats/remap, No-Intro) |
| `src/platform/windows/` | portado (VFS Win32, memoria) |
| `src/platform/sdl/` | portado (`rust/mgba-sdl`: SDL2, GL/GLES, patch, rewind, debugger, sensores) |
| `src/platform/libretro/` | portado (`rust/mgba-libretro`: 25 exports, core options) |
| Frontend | Rust: `rust/mgba-ui` (egui, paridad funcional con Qt), `rust/mgba-pure` (CLI), `rust/mgba-sdl` y `rust/mgba-libretro` |
| Qt | **paridad funcional portada** a `mgba-ui`: settings, overrides, memoria/IO/paleta/tiles/map, debugger console, GDB, scripting, library, GIF, frame viewer, undo/redo; el C++ original no se traduce (sería una segunda UI) |

## Uso

GUI (recomendado):

```powershell
cargo build --release --manifest-path rust/mgba-ui/Cargo.toml
rust/mgba-ui/target/release/mgba-ui.exe <rom>
```

Menús: File (ROM/parche/BIOS), Emulation (pausa, estados, rewind, grabación, audio),
View (escala/SGB), Tools (debugger, cheats, remap, link, Dolphin, e-Reader). Detalle en
[`rust/mgba-ui/README.md`](rust/mgba-ui/README.md).

CLI/headless:

```powershell
cargo build --release --manifest-path rust/mgba-pure/Cargo.toml
rust/mgba-pure/target/release/mgba-pure.exe <rom> [opciones]
```

Opciones principales: `--frames`, `--hash`, `--ppm`, `--wav`, `--window`, `--scale`,
`--window-dry-run`, `--audio`, `--audio-dry-run`, `--save-state`, `--load-state`,
`--rewind`/`--rewind-max`/`--rewind-to`, `--cheat`/`--cheat-file`, `--script`,
`--model`, `--sgb-border`. Detalle en [`rust/mgba-pure/README.md`](rust/mgba-pure/README.md).

## Verificación

Cada crate de `rust/ports/` tiene tests que compilan el C original con `cc` (MSVC) y comparan
Rust contra C con entradas fijas y aleatorias, además de tests propios cuando el oráculo no es
viable (threads, sockets, Lua). Criterios:

- `cargo test` y `cargo clippy --all-targets -- -D warnings` limpios por crate.
- Píxeles: los ROMs de `cinema/` reproducen sus `baseline_*.png` con **0 píxeles de diferencia**
  (GBA, GB, CGB, SGB con borde).
- Estados: guardar/cargar y rewind son byte-idénticos a una ejecución directa.
- Logs de vídeo, configs, DB No-Intro y protocolo GDB: comparación byte a byte / por paquetes
  contra el C.

Ejecutar la suite de un crate:

```sh
cargo test --manifest-path rust/ports/gba-core/Cargo.toml
```

## Fuera de alcance

- **FFmpeg** (`src/feature/ffmpeg`): vídeo y audio portados (FFV1/H.264, AAC/FLAC/Vorbis/Opus,
  decode y swresample), con round-trips. Requiere el SDK LGPL en `rust/vendor/ffmpeg`
  (ignorado por git) y `LIBCLANG_PATH` para bindgen.
- **Qt-only**: updater, Discord RPC, i18n de la UI, plugins de input y generación de forwarders.
  No afectan al emulador; el resto de funciones de usuario de Qt está en `mgba-ui`.
- Plataformas no-Windows (3DS, Wii, Switch, PSP2) y sus archivos de plataforma; requieren sus SDKs.

## Historial

El trabajo se hizo en `rust-port`, con commits por módulo y push tras verificar tests, clippy y
(píxeles/estados) donde aplica. El árbol C original se conserva como oráculo de los tests.
