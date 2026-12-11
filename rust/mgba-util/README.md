# mgba-util

Ports idiomáticos de módulos de `src/util/` de mGBA, verificados contra el C original. El C se
compila en `build.rs` con `cc` (MSVC en Windows) y se enlaza solo en los tests de integración.

| Módulo Rust | Fuente C | API | Verificación |
| --- | --- | --- | --- |
| `md5` | `src/util/md5.c` | `Md5::new/update/finalize`, `digest` | vectores conocidos + 600+ entradas aleatorias contra C |
| `sha1` | `src/util/sha1.c` | `Sha1::new/update/finalize`, `digest` | ídem |
| `ring_fifo` | `src/util/ring-fifo.c` | `RingFifo::new/size/write/read/clear` | 3000 operaciones aleatorias por capacidad contra C |
| `circle_buffer` | `src/util/circle-buffer.c` | `CircleBuffer` (write/read/dump/force/truncate, tipos 8/16/32) | 3000 operaciones aleatorias por capacidad contra C |
| `audio_buffer` | `src/util/audio-buffer.c` | `AudioBuffer` (write/read/dump/peek) | 2000 operaciones aleatorias por capacidad/canales contra C |
| `string` | `src/util/string.c` | UTF-8/16, comparación, hex, quoted strings, wildcard | 2000+ casos por función contra C (excepto GBK) |
| `vector` | `src/util/vector.c` | `Vector<T>` con append/resize/shift/unshift/copy | 4000 operaciones aleatorias contra `IntList` |
| `table` | `src/util/table.c` | `Table<V>` (u32) y `HashTable<V>` (bytes) | 3000 operaciones por tabla, incluido orden de iteración |
| `vfs` | `vfs-mem.c`, `vfs-fifo.c`, `vfs-fd.c` | `MemoryFile`, `FifoFile`, `DiskFile` con el trait `VFile` | 4000 operaciones por backend contra el C (mem, fifo, fd) |
| `formatting` | `src/util/formatting.c` | `format_g` (`%.6g` en locale C) | 20.000 floats aleatorios contra `ftostr_u` |
| `configuration` | `src/util/configuration.c` + inih | `Configuration` (get/set/enumerate, INI read/write) | 1500 ops + lectura/escritura byte a byte contra el C |
| `timing` | `src/core/timing.c` | `Timing` (schedule/tick/interrupt/reroot, callbacks con `&mut Timing`) | 5000 operaciones aleatorias contra `mTiming` |

```sh
cargo test --manifest-path rust/mgba-util/Cargo.toml
cargo clippy --manifest-path rust/mgba-util/Cargo.toml --all-targets -- -D warnings
```

## Notas de fidelidad

- `RingFifo` conserva la regla del C de no partir operaciones al envolver (devuelve 0 si no cabe
  contiguo), incluido el caso de punteros "tocándose".
- `CircleBuffer::write_force` sobrescribe lo más viejo; `dump` no consume y replica el cálculo de
  `remaining` del C.
- `AudioBuffer` trabaja en frames intercalados `i16`; `write` usa `write_force`.
- Las lecturas tipadas (`read_u16`/`read_u32`) son todo-o-nada.
- `Table`/`HashTable` conservan el tamaño de bucket, el crecimiento x4, el reemplazo por
  `swap_remove` y el orden de iteración del C. La clave de `HashTable` es propiedad del mapa.
- `Vector::unshift` replica la duplicación del tramo que hace el `memmove` del C.

## Bugs del C que el port corrige (ADR-005)

- `utf8to16`/`utf16to8` desbordan el buffer cuando el total crece más que su único `realloc`
  (p. ej. una unidad UTF-16 seguida de un astral). El port calcula el tamaño suficiente.
- `TableClear`/`HashTableClear` no resetean `size` en el C; el port lo deja en 0.
- `resize` positivo de `Vector` expone memoria sin inicializar en el C; el port inicializa.
  Los tests diferenciales evitan esos caminos y usan tests propios.

## Pendiente

`vfs-dirent` (en Windows mGBA usa `src/platform/windows/vfs-w32.c`, no `dirent.h`), `vfs-file`
(`FILE*`), `zip`/`lzma`, `gbkToUtf8` (necesita la tabla de 52k entradas) y el resto de `src/util/`.
