# mGBA → Rust (Windows), plan de port

Este fork (`skeletorflet/mgba`) arranca el port de mGBA a Rust. El objetivo de esta fase es
**Windows x86_64** y un core escrito módulo a módulo en Rust, verificado contra el C original
con casos grabados. El frontend Qt actual no se toca todavía.

## Estado

| Pieza | Estado |
| --- | --- |
| Fork | `skeletorflet/mgba`, upstream `mgba-emu/mgba` |
| Análisis `rust-anything analyze --lang c --whole-app` | `PLAN.md`: 383 unidades |
| Módulos portados y con `gate` en verde | `src/util/crc32.c` (205 casos), `src/util/hash.c` (213 casos) |
| Build Windows de los crates | `cargo build --release` → `crc32_rs.dll`, `hash_rs.dll` |
| Toolchain de verificación C | WSL Ubuntu + Rust 1.100 + `zig cc` + `rust-anything` 5.3.1 |

Tamaño real del objetivo (sin `src/third-party`):

| Parte | Líneas |
| --- | ---: |
| C/H relevantes para Windows (core, util, debugger, soporte GB) | ~123,000 |
| Solo `.c`, mismos directorios | ~98,600 |
| Frontend Qt (C++) | ~38,800 |

No es un port de una sesión: es un proyecto de varios meses. El orden y la verificación son lo
que lo hace viable.

## Estrategia

1. **C ABI por módulo.** Cada unidad se porta como crate Rust que exporta los mismos símbolos C
   (`extern "C"`, mismos nombres y firmas). Se enlaza en lugar del objeto C y el resto de mGBA
   sigue compilando igual. No hay "big bang".
2. **El frontend Qt se queda.** Windows usa `src/platform/windows` (209 líneas) y el frontend Qt.
   El core Rust se enlaza detrás del mismo ABI; después se decide si se escribe una UI nativa.
3. **Fuera de alcance ahora:** 3DS, PSP2, Switch, Wii, SDL, libretro, Python, opengl, script/Lua.
   Se excluyen del build hasta que exista una razón para portarlos.
4. **Una unidad, un gate.** `rust-anything record → diff → gate` exige 200+ casos por función,
   `fmt`, `clippy -D warnings`, tests, sin `unsafe` en `port.rs`, y comparación exacta. Una unidad
   no se da por portada sin eso.

## Orden de port (por dependencia, no por tamaño)

| Fase | Módulos | Líneas C aprox. | Riesgo |
| --- | --- | ---: | --- |
| 0 | `src/util/`: crc32, hash (hechos), md5, sha1, string, vector, table, vfs | 17.5k | medio: punteros, ownership |
| 1 | `src/core/`: core, config, log, input, bitmap, directories | 9.3k | alto: estado global y callbacks |
| 2 | `src/gba/`: io, memory, dma, timer, video, audio, cart/, serialize | 24.2k | alto: ciclos y precisión |
| 3 | `src/arm/`: CPU ARM7TDMI, decoder-*, isa-* | 3.9k | muy alto: timing, flags, JIT |
| 4 | `src/gb/` + `src/sm83/` (si se mantiene GB) | 18.0k | alto |
| 5 | `src/debugger/`, `src/feature/` | 11.7k | medio |
| 6 | Frontend Windows nativo (opcional) | — | decisión de producto |

`src/util/md5.c`, `sha1.c`, `string.c` y `vector.c` son el siguiente lote natural. Las funciones
que reciben `struct` opacos o punteros con ownership (p. ej. `fileCrc32(struct VFile*)`) quedan en
C hasta diseñar su API Rust; `rust-anything` las lista en `rust/<crate>/README.md` como "Kept in C".

## Verificación en esta máquina

`rust-anything` graba y compara unidades C solo en Linux/macOS (necesita `fork`), así que Windows
usa WSL como entorno de verificación; el código Rust compila igual para Windows con MSVC.

Ya instalado en WSL:

```sh
rustup (1.100.1) + clippy + rustfmt
zig 0.17.1 como `cc` (no hay gcc ni root):
  ~/.local/bin/cc -> zig cc
rust-anything 5.3.1 (binario Linux en ~/.local/bin)
```

El grabador de `rust-anything` compila **todo** el árbol C de golpe; mGBA selecciona fuentes por
plataforma en CMake, así que hay que acotarlo. El wrapper está en
[`rust/tools/cc-mgba.sh`](rust/tools/cc-mgba.sh): conserva solo el `.c` de la unidad
(`MGBA_KEEP`) y añade los defines del core.

Reproducir un módulo:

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
# cargo fmt --manifest-path ...
rust-anything gate   "$MGBA_ROOT/rust/hash-rs"
```

En Windows:

```sh
cargo build --release --manifest-path rust/hash-rs/Cargo.toml
```

## Riesgos que hay que resolver antes de la fase 2

- **Ownership de punteros**: `VFile`, `struct Table`, callbacks y ciclos. El bridge C los deja en C
  a propósito; hay que decidir si el port usa `Box`/`Arc` o mantiene esos tipos en C.
- **Semántica C**: `-fwrapv` (enteros con overflow definido), lecturas no alineadas, unions,
  bitfields y layout de structs. Los casos grabados cubren valores, no UB.
- **Timing**: el core GBA corre a 16.78 MHz; un intérprete Rust debe medirse contra mGBA, no
  asumirse más rápido. `rust-anything bench` solo compara la unidad aislada.
- **ROMs**: el repo no trae ROMs. La equivalencia de la app completa necesita test ROMs o
  savestates legales que aporte el usuario; los casos de unidad no los necesitan.
- **Rendimiento del grabador C**: compila el árbol una vez por `record` (~20 s con el wrapper
  acotado). No ejecutar `record` en CI sobre todo el repo.

## Siguiente paso recomendado

1. Cerrar la fase 0 en `src/util/` (md5, sha1, string, vector, table, vfs) con gates individuales.
2. Escribir `mgba-core` como crate que reexporta los ports y sustituye los objetos C uno por uno
   en el build de Windows (CMake), midiendo con los test de mGBA.
3. Solo entonces entrar en `src/core/` y `src/gba/`.

Los crates generados, los casos grabados (`cases.jsonl`) y el `rust-anything.json` de cada unidad
están versionados: cualquiera puede repetir `diff`/`gate` y obtener el mismo resultado.
