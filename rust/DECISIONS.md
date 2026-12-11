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

## ADR-004: Ownership de VFS

Estado: aceptada (2026-12-10)

Contexto: `src/util/vfs.c` y sus backends (`vfs-file`, `vfs-mem`, `vfs-fd`, `vfs-fifo`,
`vfs-dirent`, `vfs-zip`, `vfs-lzma`) modelan archivos y directorios con `struct VFile`/`VDir`
llenos de punteros a función, flags `O_*`, offsets `off_t` y resultados por puntero. El core C
los guarda como `VFile*` durante toda su vida y algunos se comparten (savestates, screenshots).

Decisión:

- La API pública Rust usa traits con ownership:
  - `trait VFile: Read + Write + Seek` con `len`, `truncate`, `flush` y una operación de mapa
    explícita donde haga falta.
  - `trait Vfs` para abrir/crear, `trait VDir` para listar.
  - Devolver `Box<dyn VFile>`/`Box<dyn VDir>`; la compartición es explícita con
    `Arc<Mutex<T>>` solo donde el C comparte de verdad.
- Errores con `std::io::Result`, no códigos `int`; modos con un enum (`Read`, `ReadWrite`,
  `Create`, ...) en vez de `O_RDONLY|O_CREAT`; seek con `SeekFrom`.
- Rutas como `&Path`/`OsStr`, no `char*`; la conversión vive en el shim de integración C.
- El core C sigue con su VFS hasta que `src/core` esté portado. Los módulos nuevos exponen un
  adaptador `extern "C"` solo en la frontera, nunca punteros crudos en la API Rust.
- Orden de port: `vfs-mem` → `vfs-fifo` → `vfs-file`/`vfs-fd`/`vfs-dirent` → `zip`/`lzma`
  (dependencias externas) al final.

Consecuencias:

- Un `VFile` Rust no puede quedar colgando: el dueño es el `Box`/`Arc`, no el llamador.
- Los consumidores del core se migran de a uno; mientras tanto convive el VFS C.
- Las funciones que dependen de mmap o de descriptores del sistema se prueban contra el C con
  un oráculo y un directorio temporal.

## ADR-005: bugs del C que el port corrige

Estado: aceptada (2026-12-10)

Contexto: al comparar los ports contra el C aparecieron comportamientos indefinidos o
inconsistentes que no se pueden reproducir en Rust seguro:

1. `utf8to16`/`utf16to8` calculan el tamaño del buffer con un solo `realloc` al duplicar; si el
   total crece más que eso (por ejemplo un código de 1 unidad UTF-16 seguido de uno astral),
   escriben fuera del buffer.
2. `TableClear` y `HashTableClear` vacían las listas pero no ponen `table->size = 0`, así que
   `TableSize` sigue devolviendo el tamaño anterior.
3. `resize` positivo de los vectores expone memoria sin inicializar (calloc/realloc).

Decisión: el port Rust usa la semántica correcta (crecimiento suficiente, `size = 0` al limpiar,
slots inicializados). Los tests diferenciales no comparan esos caminos contra el C; los cubren
con tests propios.

Consecuencias: hay diferencias observables solo donde el C tenía UB o estado inconsistente. Se
documentan aquí y en el README del crate. Cualquier consumidor que dependiera del bug recibe el
comportamiento correcto.

Actualización (2026-12-10): implementados `MemoryFile` (`VFileMemChunk`), `FifoFile` y `DiskFile`
(`VFileOpenFD`) sobre el trait. `VFileFromMemory`/`VFileFromConstMemory` quedan para cuando un
consumidor del core necesite una vista prestada de tamaño fijo. `vfs-dirent` no aplica a Windows:
mGBA usa `src/platform/windows/vfs-w32.c`.
