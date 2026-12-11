# mgba-app — primer build nativo en Rust

Ventana, input, pacing y audio en Rust. El core emulado sigue siendo el C de mGBA durante la
migración: `src/shim.c` es la única frontera C que usa la app, y los módulos ya portados
(`crc32`, `hash32`, `md5`, `sha1`) se irán enlazando en su lugar.

## Construir

1. Core C estático (una vez; requiere Visual Studio Build Tools y CMake):

```powershell
pwsh -File rust/tools/build-core.ps1
```

Genera `build-win/Release/mgba.lib` con GBA + GB + GBC, sin Qt/SDL/GL.

2. App Rust:

```sh
cargo build --release --manifest-path rust/mgba-app/Cargo.toml
```

Si el `mgba.lib` está en otra ruta: `MGBA_LIB_DIR=<dir con mgba.lib> cargo build ...`.

## Ejecutar

```sh
rust/mgba-app/target/release/mgba-app.exe <rom.gba|rom.gb|rom.gbc>
```

Controles: `Z`=A, `X`=B, `Backspace`=Select, `Enter`=Start, flechas=D-pad, `A`=L, `S`=R,
`Esc`=salir. La ventana se redimensiona manteniendo el aspecto (vecino más cercano).

Verificado con los ROMs de prueba del repo:

- `cinema/gba/blend/disabled-bg-semitrans-blend/test.gba`
- `cinema/gb/acid/dmg-acid2/test.gb`
- `cinema/gb/acid/cgb-acid2/test.gbc`

Los tres renderizan y el cierre de ventana termina el proceso sin errores.

## Límites de este build

- El core es C: todavía no es un emulador Rust. Sustituir el shim por los módulos portados es
  el trabajo de las fases siguientes.
- Audio: salida por `cpal`, remuestreo lineal por frame. Sin ajustes de latencia.
- Sin menús, savestates, cheats ni configuración; esas piezas llegan con el frontend completo.
