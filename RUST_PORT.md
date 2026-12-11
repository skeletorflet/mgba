# mGBA → Rust (Windows), plan de port

Este fork (`skeletorflet/mgba`) arranca el port de mGBA a Rust. Objetivo: **Windows x86_64,
GBA + GB + GBC, y frontend nativo en Rust** (sin Qt en el producto final). El core se porta
módulo a módulo, verificado contra el C original.

Decisiones de arquitectura en [`rust/DECISIONS.md`](rust/DECISIONS.md).

## Estado

| Pieza | Estado |
| --- | --- |
| Fork | `skeletorflet/mgba`, upstream `mgba-emu/mgba` |
| Análisis `rust-anything analyze --lang c --whole-app` | `PLAN.md`: 383 unidades |
| Módulos C verificados con `rust-anything gate` | `src/util/crc32.c` (205 casos), `src/util/hash.c` (213 casos) |
| `mgba-util` (Rust idiomático, verificado contra C) | `md5`, `sha1`, buffers, `string`, `vector`, `table`/`HashTable`, `vfs` mem/fifo/fd, `formatting`, `configuration`, `timing` — 36 tests diferenciales en verde |
| Build Windows | DLLs de los crates C-ABI; `cargo test` de `mgba-util` con MSVC |
| **Primer build de la app** | `mgba-app`: ventana Rust, input, audio y frame loop; core C por ahora. Corre GBA, GB y GBC (ROMs de `cinema/`) |
| Toolchain de verificación C | WSL Ubuntu + Rust 1.100 + `zig cc` + `rust-anything` 5.3.1 |

Tamaño real del objetivo (sin `src/third-party`):

| Parte | Líneas |
| --- | ---: |
| C/H relevantes para Windows (core GBA+GB, util, debugger) | ~123,000 |
| Solo `.c`, mismos directorios | ~98,600 |
| Frontend Qt (C++, a reemplazar) | ~38,800 |

No es un port de una sesión: es un proyecto de varios meses. El orden y la verificación son lo
que lo hace viable.

## Estrategia

1. **C ABI por módulo cuando la firma es plana.** `crc32`, `hash32` y similares se portan como
   crate que exporta los mismos símbolos C; se enlazan en lugar del objeto original.
2. **API Rust idiomática cuando hay estado.** `md5`/`sha1` usan structs con ownership
   (`Md5::new/update/finalize`) en vez de punteros a contexto. Se verifican con tests
   diferenciales que compilan el C original como oráculo (`cc` + `build.rs`).
3. **Frontend nativo Rust, no Qt.** Stack: `winit` (ventana/input), `softbuffer` (framebuffer,
   escalado; `wgpu` llegará para shaders), `cpal` (audio), `egui` (menús/config/debugger) y `rfd` (diálogos). Qt se
   queda solo como oráculo de comportamiento hasta la paridad; no se enlaza en el producto final.
   Motivo: un solo toolchain, sin FFI C++ ni ownership compartido con Qt, y el mismo core sirve
   para Windows y (más adelante) otras plataformas.
4. **Alcance actual:** GBA + GB + GBC. Fuera: 3DS, PSP2, Switch, Wii, SDL, libretro, Python,
   script/Lua. `src/platform/windows` (209 líneas) se reemplaza por el frontend Rust.
5. **Una unidad, una prueba.** Cambios planos: `rust-anything record → diff → gate` (200+ casos,
   `fmt`, `clippy -D warnings`, tests, sin `unsafe` en `port.rs`). Cambios con estado: tests
   diferenciales `cargo test` contra el C compilado. Sin una de las dos, la unidad no está portada.

## Primer build (probarlo)

`rust/mgba-app` es una app nativa Rust: `winit` (ventana/input), `softbuffer` (framebuffer
escalado) y `cpal` (audio). El core emulado sigue siendo el C de mGBA durante la migración;
`rust/mgba-app/src/shim.c` es la única frontera C que llama la app.

```powershell
pwsh -File rust/tools/build-core.ps1                  # build-win/Release/mgba.lib
cargo build --release --manifest-path rust/mgba-app/Cargo.toml
rust/mgba-app/target/release/mgba-app.exe <rom.gba|rom.gb|rom.gbc>
```

Controles: `Z`=A, `X`=B, `Backspace`=Select, `Enter`=Start, flechas=D-pad, `A`=L, `S`=R,
`Esc`=salir. Probado con los ROMs de prueba del repo:

| ROM | Resultado |
| --- | --- |
| `cinema/gba/blend/disabled-bg-semitrans-blend/test.gba` | renderiza, frame loop estable |
| `cinema/gb/acid/dmg-acid2/test.gb` | renderiza |
| `cinema/gb/acid/cgb-acid2/test.gbc` | renderiza |
| cierre de ventana | el proceso termina sin crash |

Límites de este build: core C (todavía no es un emulador Rust), audio con remuestreo lineal,
sin menús/savestates/cheats. La app existe para que el frontend y el core se prueben desde ya;
las fases siguientes sustituyen el shim por los módulos portados.

## Orden de port (por dependencia, no por tamaño)

| Fase | Módulos | Líneas C aprox. | Riesgo |
| --- | --- | ---: | --- |
| 0 | `src/util/`: crc32, hash, md5, sha1, buffers, string, vector, table, vfs mem/fifo/fd, formatting, configuration (hechos); `src/core/timing.c` (hecho); vfs dirent/file/zip y resto de core (pendiente) | 17.5k | medio: punteros, ownership |
| 1 | `src/core/`: core, config, log, input, bitmap, directories | 9.3k | alto: estado global y callbacks |
| 2 | `src/gba/`: io, memory, dma, timer, video, audio, cart/, serialize | 24.2k | alto: ciclos y precisión |
| 3 | `src/arm/`: CPU ARM7TDMI, decoder-*, isa-* | 3.9k | muy alto: timing, flags, JIT |
| 4 | `src/gb/` + `src/sm83/`: GB/GBC completo | 18.0k | alto |
| 5 | `src/debugger/`, `src/feature/` | 11.7k | medio |
| 6 | Frontend `mgba-app`: winit + softbuffer + cpal + egui (wgpu para shaders) | — | alto: 38.8k de Qt a reescribir |

Las funciones que reciben `struct` opacos o punteros con ownership (p. ej. `fileCrc32(struct
VFile*)`) no entran por el bridge C; se portan con API Rust propia y tests diferenciales, o se
quedan en C hasta que su dueño esté portado. `rust-anything` las lista en
`rust/<crate>/README.md` como "Kept in C".

## Verificación

Dos vías, según la forma de la API:

1. **Unidades C planas** (`rust-anything`, solo Linux/macOS por `fork`; en Windows se usa WSL):
   compila el `.c` original a `.so`, graba 200+ casos y compara. El grabador compila todo el
   árbol C de golpe, así que se acota con [`rust/tools/cc-mgba.sh`](rust/tools/cc-mgba.sh)
   (`MGBA_KEEP` + defines del core).
2. **Unidades con estado** (`cargo test` nativo en Windows): `build.rs` compila el C original con
   `cc` (MSVC) y los tests comparan Rust contra C con entradas fijas y aleatorias. Es el patrón de
   `rust/mgba-util/tests/oracle.rs`.

Reproducir una unidad plana:

```sh
# en WSL, con PATH que incluya ~/.local/bin y ~/.cargo/bin
cp rust/tools/cc-mgba.sh ~/.local/bin/cc && chmod +x ~/.local/bin/cc
export MGBA_ROOT=/mnt/c/Users/July/Desktop/rusta/mgba
export MGBA_KEEP=src/util/hash.c

rust-anything bridge "$MGBA_ROOT" src/util/hash.c
# editar rust/hash-rs/src/port.rs
rust-anything record "$MGBA_ROOT/rust/hash-rs"
rust-anything build  "$MGBA_ROOT/rust/hash-rs"
rust-anything diff   "$MGBA_ROOT/rust/hash-rs"
rust-anything gate   "$MGBA_ROOT/rust/hash-rs"
```

Reproducir una unidad con estado:

```sh
cargo test --manifest-path rust/mgba-util/Cargo.toml
```

## Riesgos que hay que resolver antes de la fase 2

- **Ownership de punteros**: `VFile`, `struct Table`, callbacks y ciclos. Cada tipo se decide una
  vez (`Box`/`Arc`/índice en arena) antes de portar a sus consumidores.
- **Semántica C**: `-fwrapv` (overflow definido), lecturas no alineadas, unions, bitfields y
  layout de structs. Los casos grabados cubren valores, no UB.
- **Timing**: el core GBA corre a 16.78 MHz; el intérprete Rust debe medirse contra mGBA. Los
  tests diferenciales no miden rendimiento.
- **ROMs**: el repo no trae ROMs. La equivalencia de la app completa necesita test ROMs o
  savestates legales que aporte el usuario; los casos de unidad no los necesitan.
- **Frontend**: reescribir 38.8k líneas de Qt es trabajo de producto, no solo de core. Se empieza
  cuando exista un framebuffer y audio del core; antes no hay nada que mostrar.

## Siguiente paso recomendado

1. Cerrar `src/util/` con los dos patrones ya probados: `string`, `vector`, `table`, `vfs`
   (API Rust + oráculo C) y las funciones planas que admitan bridge.
2. Crear `mgba-core` como fachada que reúne los ports y sustituye objetos C uno por uno en el
   build de Windows, midiendo con los tests de mGBA.
3. Entrar en `src/core/` y `src/gba/`; después `src/gb/` + `src/sm83/`.
4. Construir `mgba-app` cuando exista framebuffer + audio del core.

Los crates, los casos grabados (`cases.jsonl`) y el `rust-anything.json` de cada unidad están
versionados: cualquiera puede repetir `diff`/`gate`/`cargo test` y obtener el mismo resultado.
