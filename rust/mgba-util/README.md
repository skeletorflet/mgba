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

```sh
cargo test --manifest-path rust/mgba-util/Cargo.toml
cargo clippy --manifest-path rust/mgba-util/Cargo.toml --all-targets -- -D warnings
```

Notas de fidelidad:

- `RingFifo` conserva la regla del C de no partir operaciones al envolver (devuelve 0 si no cabe
  contiguo), incluido el caso de punteros "tocándose".
- `CircleBuffer::write_force` sobrescribe lo más viejo; `dump` no consume y replica el cálculo de
  `remaining` del C (aunque parezca conservador).
- `AudioBuffer` trabaja en frames intercalados `i16`; `write` usa `write_force`, como el original.
- Las lecturas tipadas (`read_u16`/`read_u32`) son todo-o-nada: si no hay bytes suficientes no
  consumen, igual que `mCircleBufferRead16/32`.

Pendiente de este directorio: `string`, `vector`, `table`, `vfs` y el resto de `src/util/`.
`vector.c` es macro-heavy y `table.c`/`vfs.c` tienen ownership por punteros; requieren diseño de
API antes de portarlos.
