# Decisiones de arquitectura

## ADR-001: Frontend nativo en Rust, sin Qt

Estado: aceptada (2026-12-10)

Contexto: mGBA trae un frontend Qt de ~38.800 líneas C++. El port busca un producto final en
Rust para Windows; mantener Qt obliga a un límite C++/Rust permanente, a compartir ownership por
FFI y a dos toolchains.

Decisión: el producto final usa un frontend Rust: `winit` para ventana e input, `wgpu` para el
framebuffer (escalado y shaders; el primer build usa `softbuffer` por simplicidad), `cpal` para
audio, `egui` para menús/configuración/debugger y `rfd` para diálogos. Qt no se enlaza en el
binario final; durante el desarrollo se usa la app Qt original solo como oráculo de comportamiento.

Consecuencias:
- Un solo lenguaje y toolchain; el mismo core puede compilar para otras plataformas después.
- Hay que reescribir la funcionalidad de UI (menús, ajustes, estados, cheats, debugger, rewind).
- El bootstrap (`rust/mgba-app`) ya compila con el core C detrás del shim: permite probar la
  ventana, el input, el audio y el frame loop desde ahora mientras el core se porta.
- `src/platform/windows` (209 líneas) se sustituye por el frontend Rust.

## ADR-002: Alcance GBA + GB + GBC

Estado: aceptada (2026-12-10)

Contexto: mGBA emula GBA, GB y GBC con dos cores (`arm` + `sm83`) y dos máquinas (`gba`, `gb`).

Decisión: el port cubre los tres sistemas. Se portan `src/arm`, `src/gba`, `src/gb` y
`src/sm83`; no se recorta GB/GBC.

Consecuencias:
- ~18.000 líneas más de C en el alcance.
- Los tipos compartidos (`core`, `util`, `debugger`) deben diseñarse para ambos cores desde el
  principio, no como un caso especial de GBA.

## ADR-003: Dos patrones de verificación

Estado: aceptada (2026-12-10)

Contexto: el bridge C de `rust-anything` solo admite funciones con firmas planas; las APIs con
`struct` opacos o punteros de salida quedan "Kept in C". Además, grabar unidades C requiere
`fork` y por tanto Linux/macOS/WSL.

Decisión:
- Firmas planas: crate C-ABI + `rust-anything record/diff/gate`.
- Estado/ownership: API Rust idiomática + tests diferenciales que compilan el `.c` original con
  `cc` (MSVC en Windows) y comparan entradas fijas y aleatorias.

Consecuencias:
- La verificación con estado corre nativa en Windows (`cargo test`), sin WSL.
- Cada unidad declara en su README qué patrón usa y qué quedó en C.
