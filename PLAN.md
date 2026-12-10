# Rust migration plan: mgba (C)

39 packages, 603 source files (376758 lines), 38 test files, 0 UI files, grouped into 383 units.

| Ready | Caution | Blocked | Keep in source language |
| ---: | ---: | ---: | ---: |
| 28 | 321 | 0 | 34 |

> 416 files had parse errors: units that hold one have partial results, and are marked caution unless they were already blocked or kept.

## Start here

Best first ports: safe to port (readiness) and worth porting (loops and string work, tests, size).

| # | Unit | Lines | Priority | Readiness | Tests | Bridge | Main risks |
| ---: | --- | ---: | ---: | ---: | ---: | --- | --- |
| 1 | `src/util/crc32.c` | 87 | 63 | 82 | 0 | C ABI | Pointers and manual memory (4); Integer width and overflow (1) |
| 2 | `src/util/formatting.c` | 76 | 53 | 73 | 0 | C ABI | Pointers and manual memory (16); String offsets and slicing (3) |
| 3 | `src/platform/psp2/psp2-memory.c` | 23 | 42 | 78 | 0 | C ABI | Pointers and manual memory (4) |
| 4 | `opt/libgba/` | 62 | 37 | 58 | 0 | C ABI | Pointers and manual memory (15); String offsets and slicing (2); Null references (4) |

### `src/util/crc32.c`

87 lines in 1 file, wave 0, priority 63, readiness 82, bridge **C ABI**.

- 2 system libraries dependencies not in the crate table: check them by hand.
- Leaf: imports no other unit.
- Pointers and manual memory x4: `src/util/crc32.c:99`, `src/util/crc32.c:104`, `src/util/crc32.c:105`
- Integer width and overflow x1: `src/util/crc32.c:109`

### `src/util/formatting.c`

76 lines in 1 file, wave 0, priority 53, readiness 73, bridge **C ABI**.

- 1 system libraries dependency not in the crate table: check it by hand.
- Leaf: imports no other unit.
- Pointers and manual memory x16: `src/util/formatting.c:10`, `src/util/formatting.c:19`, `src/util/formatting.c:30`
- String offsets and slicing x3: `src/util/formatting.c:15`, `src/util/formatting.c:20`, `src/util/formatting.c:25`

### `src/platform/psp2/psp2-memory.c`

23 lines in 1 file, wave 0, priority 42, readiness 78, bridge **C ABI**.

- 3 system libraries dependencies not in the crate table: check them by hand.
- Leaf: imports no other unit.
- No tests found: write characterization tests against the original code first.
- Pointers and manual memory x4: `src/platform/psp2/psp2-memory.c:11`, `src/platform/psp2/psp2-memory.c:20`, `src/platform/psp2/psp2-memory.c:21`

### `opt/libgba/`

62 lines in 1 file, wave 0, priority 37, readiness 58, bridge **C ABI**.

- 3 system libraries dependencies not in the crate table: check them by hand.
- Leaf: imports no other unit.
- No tests found: write characterization tests against the original code first.
- Pointers and manual memory x15: `opt/libgba/mgba.c:35`, `opt/libgba/mgba.c:40`, `opt/libgba/mgba.c:44`
- String offsets and slicing x2: `opt/libgba/mgba.c:39`, `opt/libgba/mgba.c:48`
- Null references x4: `opt/libgba/mgba.c:65`, `opt/libgba/mgba.c:66`, `opt/libgba/mgba.c:73`

## Why these picks, and what is left to decide

- `src/util/crc32.c`: Pick 1 of 4: priority 63, readiness 82, 87 lines, status ready.
  - No Rust crate is known for `<mgba-util/crc32.h>`, `<mgba-util/vfs.h>`: find one, or port them first.
  - 2 of 3 exports cannot cross the bridge as declared: `bridge` keeps them in the original and says why.
  - Look at `src/util/crc32.c:99`, `src/util/crc32.c:104`, `src/util/crc32.c:105`.
- `src/util/formatting.c`: Pick 2 of 4: priority 53, readiness 73, 76 lines, status ready.
  - No Rust crate is known for `<mgba-util/formatting.h>`: find one, or port it first.
  - 3 of 5 exports cannot cross the bridge as declared: `bridge` keeps them in the original and says why.
  - Look at `src/util/formatting.c:10`, `src/util/formatting.c:19`, `src/util/formatting.c:30`, `src/util/formatting.c:15`, `src/util/formatting.c:20`.
- `src/platform/psp2/psp2-memory.c`: Pick 3 of 4: priority 42, readiness 78, 23 lines, status ready.
  - No Rust crate is known for `<mgba-util/memory.h>`, `<psp2/kernel/sysmem.h>`, `<psp2/types.h>`: find one, or port them first.
  - 1 of 2 exports cannot cross the bridge as declared: `bridge` keeps it in the original and says why.
  - Look at `src/platform/psp2/psp2-memory.c:11`, `src/platform/psp2/psp2-memory.c:20`, `src/platform/psp2/psp2-memory.c:21`.
- `opt/libgba/`: Pick 4 of 4: priority 37, readiness 58, 62 lines, status ready.
  - No Rust crate is known for `<gba_types.h>`, `<mgba.h>`, `<sys/iosupport.h>`: find one, or port them first.
  - 4 of 6 exports cannot cross the bridge as declared: `bridge` keeps them in the original and says why.
  - Look at `opt/libgba/mgba.c:35`, `opt/libgba/mgba.c:40`, `opt/libgba/mgba.c:44`, `opt/libgba/mgba.c:39`, `opt/libgba/mgba.c:48`.

## Order by package

Packages come after the workspace packages they use. Inside a package, port by wave: a unit's imports are in earlier waves.

### 1. mgba (`.`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/lzma/Util/LzmaLib/` | caution | 9 | 96 | C ABI | - |
| 0 | `include/mgba/internal/` | ready | 22 | 85 | C ABI | Pointers and manual memory (10) |
| 0 | `src/platform/posix/` | caution | 27 | 84 | C ABI | Pointers and manual memory (6) |
| 0 | `include/mgba/internal/sm83/` | ready | 519 | 83 | C ABI | Reflection and prototypes (3) |
| 0 | `include/mgba-util/patch/` | caution | 38 | 76 | C ABI | Pointers and manual memory (5) |
| 0 | `include/mgba/core/` | caution | 45 | 76 | C ABI | Pointers and manual memory (11) |
| 0 | `include/mgba-util/platform/switch/` | ready | 65 | 69 | C ABI | Pointers and manual memory (16); Reflection and prototypes (1) |
| 0 | `include/mgba/` | ready | 11 | 68 | C ABI | - |
| 0 | `include/mgba-util/platform/psp2/` | caution | 135 | 67 | C ABI | Pointers and manual memory (46); Reflection and prototypes (1) |
| 0 | `include/mgba-util/platform/3ds/` | ready | 64 | 66 | C ABI | Pointers and manual memory (20); Reflection and prototypes (1) |
| 0 | `opt/libgba/` | ready | 62 | 58 | C ABI | Pointers and manual memory (15); String offsets and slicing (2) |
| 0 | `include/mgba-util/platform/posix/` | caution | 94 | 52 | C ABI | Pointers and manual memory (23); Concurrency (2) |
| 0 | `include/mgba/internal/arm/` | keep | 636 | 46 | C ABI | Pointers and manual memory (7); Platform-specific C (asm, volatile, bitfields, packing) (6) |
| 0 | `include/mgba/script/` | caution | 606 | 44 | C ABI | Pointers and manual memory (5); Reflection and prototypes (126) |
| 0 | `src/platform/example/client-server/` | caution | 245 | 40 | C ABI | Pointers and manual memory (43); Null references (11) |
| 0 | `src/third-party/inih/` | caution | 220 | 37 | C ABI | Pointers and manual memory (62); String offsets and slicing (8) |
| 0 | `src/platform/windows/` | caution | 172 | 27 | C ABI | Pointers and manual memory (68); String offsets and slicing (4) |
| 0 | `include/mgba-util/` | caution | 311 | 13 | C ABI | Pointers and manual memory (24); Reflection and prototypes (62) |
| 0 | `include/mgba-util/platform/windows/` | keep | 474 | 8 | C ABI | Pointers and manual memory (79); String offsets and slicing (6) |
| 0 | `src/platform/` | caution | 319 | 0 | C ABI | Pointers and manual memory (97); String offsets and slicing (1) |
| 0 | `src/platform/libretro/` | caution | 16801 | 0 | C ABI | Pointers and manual memory (247); String offsets and slicing (28) |
| 0 | `src/platform/opengl/` | caution | 1431 | 0 | C ABI | Pointers and manual memory (321); String offsets and slicing (80) |
| 0 | `src/third-party/lzma/` | keep | 17838 | 0 | C ABI | Pointers and manual memory (3027); Platform-specific C (asm, volatile, bitfields, packing) (3) |
| 0 | `src/third-party/sqlite3/` | keep | 168663 | 0 | C ABI | Pointers and manual memory (31512); String offsets and slicing (201) |
| 0 | `src/tools/` | caution | 1028 | 0 | C ABI | Pointers and manual memory (205); String offsets and slicing (28) |
| 1 | `src/third-party/lzma/Util/Lzma/` | caution | 207 | 50 | C ABI | Pointers and manual memory (52); String offsets and slicing (7) |
| 1 | `src/third-party/lzma/Util/SfxSetup/` | caution | 570 | 34 | C ABI | Pointers and manual memory (79); String offsets and slicing (1) |
| 1 | `src/third-party/lzma/Util/7z/` | caution | 561 | 13 | C ABI | Pointers and manual memory (107); String offsets and slicing (4) |

### 2. src/arm (`src/arm`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/arm/arm.c` | keep | 232 | 51 | C ABI | Pointers and manual memory (18); Platform-specific C (asm, volatile, bitfields, packing) (1) |
| 0 | `src/arm/decoder-thumb.c` | keep | 296 | 44 | C ABI | Pointers and manual memory (7); Platform-specific C (asm, volatile, bitfields, packing) (1) |
| 0 | `src/arm/decoder-arm.c` | keep | 395 | 43 | C ABI | Pointers and manual memory (4); Platform-specific C (asm, volatile, bitfields, packing) (1) |
| 0 | `src/arm/isa-thumb.c` | keep | 355 | 39 | C ABI | Pointers and manual memory (18); Platform-specific C (asm, volatile, bitfields, packing) (1) |
| 0 | `src/arm/isa-arm.c` | keep | 663 | 21 | C ABI | Pointers and manual memory (25); Platform-specific C (asm, volatile, bitfields, packing) (1) |
| 0 | `src/arm/decoder.c` | keep | 574 | 15 | C ABI | Pointers and manual memory (33); String offsets and slicing (13) |
| 0 | `src/arm/debugger/` | keep | 906 | 0 | C ABI | Pointers and manual memory (256); String offsets and slicing (11) |

### 3. src/core (`src/core`, portable, 2 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/core/lockstep.c` | caution | 32 | 75 | C ABI | Pointers and manual memory (9); Integer width and overflow (2) |
| 0 | `src/core/cache-set.c` | caution | 71 | 73 | C ABI | Pointers and manual memory (41); Integer width and overflow (2) |
| 0 | `src/core/timing.c` | caution | 125 | 68 | C ABI | Pointers and manual memory (46); Null references (6) |
| 0 | `src/core/sync.c` | caution | 107 | 67 | C ABI | Pointers and manual memory (37) |
| 0 | `src/core/bitmap-cache.c` | caution | 160 | 58 | C ABI | Pointers and manual memory (36); Null references (7) |
| 0 | `src/core/directories.c` | caution | 175 | 56 | C ABI | Pointers and manual memory (24); String offsets and slicing (1) |
| 0 | `src/core/rewind.c` | caution | 168 | 53 | C ABI | Pointers and manual memory (49); Null references (2) |
| 0 | `src/core/interface.c` | caution | 133 | 52 | C ABI | Pointers and manual memory (36); Integer width and overflow (9) |
| 0 | `src/core/map-cache.c` | caution | 193 | 50 | C ABI | Pointers and manual memory (91); Integer width and overflow (17) |
| 0 | `src/core/mem-search.c` | caution | 304 | 48 | C ABI | Pointers and manual memory (82); Integer width and overflow (4) |
| 0 | `src/core/tile-cache.c` | caution | 259 | 45 | C ABI | Pointers and manual memory (66); Integer width and overflow (45) |
| 0 | `src/core/log.c` | caution | 244 | 33 | C ABI | Pointers and manual memory (66); String offsets and slicing (5) |
| 0 | `src/core/thread.c` | caution | 644 | 18 | C ABI | Pointers and manual memory (223); Null references (10) |
| 0 | `src/core/input.c` | caution | 613 | 9 | C ABI | Pointers and manual memory (247); String offsets and slicing (34) |
| 0 | `src/core/cheats.c` | caution | 761 | 6 | C ABI | Pointers and manual memory (178); String offsets and slicing (18) |
| 0 | `src/core/serialize.c` | caution | 537 | 4 | C ABI | Pointers and manual memory (139); String offsets and slicing (4) |
| 0 | `src/core/config.c` | caution | 473 | 0 | C ABI | Pointers and manual memory (258); String offsets and slicing (17) |
| 0 | `src/core/core.c` | caution | 498 | 0 | C ABI | Pointers and manual memory (140); String offsets and slicing (4) |
| 0 | `src/core/scripting.c` | keep | 1338 | 0 | C ABI | Pointers and manual memory (423); Platform-specific C (asm, volatile, bitfields, packing) (1) |
| 1 | `src/core/library.c` | caution | 516 | 4 | C ABI | Pointers and manual memory (117); String offsets and slicing (14) |

### 4. src/debugger (`src/debugger`, portable, 2 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/debugger/symbols.c` | caution | 85 | 50 | C ABI | Pointers and manual memory (43); String offsets and slicing (1) |
| 0 | `src/debugger/cli-debugger-scripting.c` | caution | 113 | 49 | C ABI | Pointers and manual memory (54); Integer width and overflow (6) |
| 0 | `src/debugger/stack-trace.c` | caution | 116 | 45 | C ABI | Pointers and manual memory (51); String offsets and slicing (13) |
| 0 | `src/debugger/debugger.c` | caution | 281 | 37 | C ABI | Pointers and manual memory (90); Null references (5) |
| 0 | `src/debugger/access-logger.c` | caution | 525 | 33 | C ABI | Pointers and manual memory (118); String offsets and slicing (1) |
| 0 | `src/debugger/cli-el-backend.c` | caution | 211 | 31 | C ABI | Pointers and manual memory (81); String offsets and slicing (3) |
| 0 | `src/debugger/parser.c` | caution | 860 | 26 | C ABI | Pointers and manual memory (107); String offsets and slicing (1) |
| 0 | `src/debugger/cli-debugger.c` | caution | 1417 | 0 | C ABI | Pointers and manual memory (262); String offsets and slicing (15) |
| 0 | `src/debugger/gdb-stub.c` | caution | 816 | 0 | C ABI | Pointers and manual memory (157); String offsets and slicing (35) |

### 5. src/feature (`src/feature`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/feature/video-backend.c` | caution | 35 | 77 | C ABI | Pointers and manual memory (19) |
| 0 | `src/feature/thread-proxy.c` | caution | 183 | 48 | C ABI | Pointers and manual memory (105); Integer width and overflow (10) |
| 0 | `src/feature/proxy-backend.c` | caution | 255 | 47 | C ABI | Pointers and manual memory (101); Integer width and overflow (11) |
| 0 | `src/feature/updater.c` | caution | 200 | 20 | C ABI | Pointers and manual memory (87); String offsets and slicing (30) |
| 0 | `src/feature/sqlite3/` | caution | 344 | 12 | C ABI | Pointers and manual memory (72); String offsets and slicing (13) |
| 0 | `src/feature/commandline.c` | caution | 367 | 8 | C ABI | Pointers and manual memory (69); String offsets and slicing (5) |
| 0 | `src/feature/video-logger.c` | caution | 955 | 2 | C ABI | Pointers and manual memory (212); Null references (21) |
| 0 | `src/feature/ffmpeg/` | caution | 1131 | 0 | C ABI | Pointers and manual memory (153); String offsets and slicing (13) |
| 0 | `src/feature/gui/` | caution | 1456 | 0 | C ABI | Pointers and manual memory (435); String offsets and slicing (8) |

### 6. src/gb (`src/gb`, portable, 5 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/gb/input.c` | ready | 22 | 95 | C ABI | - |
| 0 | `src/gb/sio.c` | caution | 86 | 62 | C ABI | Pointers and manual memory (19); Integer width and overflow (3) |
| 0 | `src/gb/timer.c` | caution | 127 | 50 | C ABI | Pointers and manual memory (50); Integer width and overflow (11) |
| 0 | `src/gb/cheats.c` | caution | 167 | 44 | C ABI | Pointers and manual memory (51); Integer width and overflow (12) |
| 0 | `src/gb/serialize.c` | caution | 259 | 44 | C ABI | Pointers and manual memory (72); Integer width and overflow (5) |
| 0 | `src/gb/extra/` | caution | 284 | 43 | C ABI | Pointers and manual memory (83); Integer width and overflow (19) |
| 0 | `src/gb/overrides.c` | caution | 525 | 36 | C ABI | Pointers and manual memory (34); String offsets and slicing (2) |
| 0 | `src/gb/io.c` | caution | 697 | 35 | C ABI | Pointers and manual memory (72); Integer width and overflow (23) |
| 0 | `src/gb/sio/` | caution | 465 | 29 | C ABI | Pointers and manual memory (79); Integer width and overflow (34) |
| 0 | `src/gb/debugger/` | caution | 172 | 6 | C ABI | Pointers and manual memory (34); Integer width and overflow (11) |
| 0 | `src/gb/audio.c` | caution | 1035 | 4 | C ABI | Pointers and manual memory (182); Integer width and overflow (40) |
| 0 | `src/gb/core.c` | caution | 1413 | 0 | C ABI | Pointers and manual memory (476); String offsets and slicing (23) |
| 0 | `src/gb/gb.c` | keep | 1122 | 0 | C ABI | Pointers and manual memory (175); String offsets and slicing (1) |
| 0 | `src/gb/mbc/` | caution | 1919 | 0 | C ABI | Pointers and manual memory (183); Integer width and overflow (89) |
| 0 | `src/gb/memory.c` | caution | 1015 | 0 | C ABI | Pointers and manual memory (123); Integer width and overflow (44) |
| 0 | `src/gb/renderers/` | caution | 1214 | 0 | C ABI | Pointers and manual memory (128); Integer width and overflow (184) |
| 0 | `src/gb/video.c` | caution | 1104 | 0 | C ABI | Pointers and manual memory (164); Integer width and overflow (88) |
| 1 | `src/gb/mbc.c` | caution | 644 | 24 | C ABI | Pointers and manual memory (70); Integer width and overflow (8) |

### 7. src/gba (`src/gba`, portable, 2 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/gba/input.c` | caution | 24 | 95 | C ABI | - |
| 0 | `src/gba/hle-bios.c` | ready | 101 | 92 | C ABI | - |
| 0 | `src/gba/timer.c` | caution | 123 | 59 | C ABI | Pointers and manual memory (31); Integer width and overflow (9) |
| 0 | `src/gba/debugger/` | caution | 87 | 46 | C ABI | Pointers and manual memory (20); Integer width and overflow (8) |
| 0 | `src/gba/serialize.c` | caution | 215 | 44 | C ABI | Pointers and manual memory (53); Integer width and overflow (8) |
| 0 | `src/gba/sio.c` | caution | 426 | 43 | C ABI | Pointers and manual memory (27); Integer width and overflow (16) |
| 0 | `src/gba/overrides.c` | caution | 318 | 40 | C ABI | Pointers and manual memory (42); String offsets and slicing (2) |
| 0 | `src/gba/dma.c` | caution | 392 | 38 | C ABI | Pointers and manual memory (95); Integer width and overflow (21) |
| 0 | `src/gba/sharkport.c` | caution | 336 | 26 | C ABI | Pointers and manual memory (84); String offsets and slicing (2) |
| 0 | `src/gba/extra/` | caution | 508 | 20 | C ABI | Pointers and manual memory (116); Integer width and overflow (23) |
| 0 | `src/gba/io.c` | caution | 949 | 20 | C ABI | Pointers and manual memory (111); Integer width and overflow (45) |
| 0 | `src/gba/video.c` | caution | 440 | 17 | C ABI | Pointers and manual memory (90); Null references (5) |
| 0 | `src/gba/savedata.c` | caution | 720 | 13 | C ABI | Pointers and manual memory (99); Integer width and overflow (18) |
| 0 | `src/gba/audio.c` | caution | 484 | 12 | C ABI | Pointers and manual memory (135); Integer width and overflow (31) |
| 0 | `src/gba/cheats/` | caution | 1046 | 7 | C ABI | Pointers and manual memory (157); String offsets and slicing (3) |
| 0 | `src/gba/bios.c` | caution | 930 | 0 | C ABI | Pointers and manual memory (59); Integer width and overflow (57) |
| 0 | `src/gba/core.c` | keep | 1681 | 0 | C ABI | Pointers and manual memory (462); String offsets and slicing (27) |
| 0 | `src/gba/gba.c` | caution | 957 | 0 | C ABI | Pointers and manual memory (202); String offsets and slicing (1) |
| 0 | `src/gba/renderers/` | caution | 4593 | 0 | C ABI | Pointers and manual memory (573); String offsets and slicing (1) |
| 0 | `src/gba/sio/` | caution | 1285 | 0 | C ABI | Pointers and manual memory (377); Integer width and overflow (21) |
| 1 | `src/gba/cheats.c` | caution | 347 | 32 | C ABI | Pointers and manual memory (89); String offsets and slicing (5) |
| 1 | `src/gba/cart/` | caution | 2624 | 0 | C ABI | Pointers and manual memory (410); Integer width and overflow (115) |
| 1 | `src/gba/memory.c` | caution | 1803 | 0 | C ABI | Pointers and manual memory (164); Integer width and overflow (131) |

### 8. src/platform/3ds (`src/platform/3ds`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/platform/3ds/socket.c` | ready | 2 | 90 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/3ds/ctru-heap.c` | caution | 18 | 80 | C ABI | Pointers and manual memory (4); Null references (1) |
| 0 | `src/platform/3ds/ctr-gpu.c` | caution | 180 | 45 | C ABI | Pointers and manual memory (22); Null references (8) |
| 0 | `src/platform/3ds/3ds-vfs.c` | caution | 279 | 23 | C ABI | Pointers and manual memory (121); String offsets and slicing (15) |
| 1 | `src/platform/3ds/gui-font.c` | caution | 149 | 48 | C ABI | Pointers and manual memory (33); Division and modulo (4) |
| 1 | `src/platform/3ds/main.c` | caution | 969 | 0 | C ABI | Pointers and manual memory (169); String offsets and slicing (1) |

### 9. src/platform/psp2 (`src/platform/psp2`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/platform/psp2/psp2-common.h` | ready | 7 | 94 | C ABI | - |
| 0 | `src/platform/psp2/psp2-memory.c` | ready | 23 | 78 | C ABI | Pointers and manual memory (4) |
| 0 | `src/platform/psp2/perf.c` | caution | 45 | 70 | C ABI | Pointers and manual memory (3); Null references (4) |
| 0 | `src/platform/psp2/gui-font.c` | caution | 110 | 57 | C ABI | Pointers and manual memory (19); Integer width and overflow (2) |
| 0 | `src/platform/psp2/sce-vfs.c` | caution | 309 | 13 | C ABI | Pointers and manual memory (150); String offsets and slicing (12) |
| 1 | `src/platform/psp2/psp2-context.c` | keep | 597 | 0 | C ABI | Pointers and manual memory (167); Platform-specific C (asm, volatile, bitfields, packing) (2) |
| 2 | `src/platform/psp2/main.c` | caution | 271 | 0 | C ABI | Pointers and manual memory (51); Integer width and overflow (7) |

### 10. src/platform/python (`src/platform/python`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/platform/python/pycommon.h` | ready | 7 | 91 | C ABI | - |
| 0 | `src/platform/python/lib.h` | ready | 9 | 88 | C ABI | Pointers and manual memory (2) |
| 1 | `src/platform/python/vfs-py.c` | caution | 22 | 83 | C ABI | Pointers and manual memory (5) |
| 1 | `src/platform/python/core.c` | caution | 12 | 79 | C ABI | Pointers and manual memory (5) |
| 1 | `src/platform/python/log.c` | caution | 14 | 76 | C ABI | Pointers and manual memory (9); Integer width and overflow (1) |
| 1 | `src/platform/python/engine.c` | caution | 87 | 48 | C ABI | Pointers and manual memory (38); Integer width and overflow (3) |
| 2 | `src/platform/python/_builder.h` | caution | 62 | 13 | C ABI | Pointers and manual memory (3); Reflection and prototypes (4) |

### 11. src/platform/qt (`src/platform/qt`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/platform/qt/OpenGLBug.h` | caution | 9 | 100 | C ABI | - |
| 0 | `src/platform/qt/DiscordCoordinator.h` | caution | 11 | 96 | C ABI | - |
| 0 | `src/platform/qt/SavestateButton.h` | caution | 10 | 94 | C ABI | Null references (1) |
| 0 | `src/platform/qt/ArchiveInspector.h` | caution | 14 | 91 | C ABI | Pointers and manual memory (2); Null references (1) |
| 0 | `src/platform/qt/CheckBoxDelegate.h` | caution | 9 | 90 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/Override.h` | caution | 12 | 90 | C ABI | Pointers and manual memory (1) |
| 0 | `src/platform/qt/AboutScreen.h` | caution | 12 | 89 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/ApplicationUpdatePrompt.h` | caution | 16 | 89 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/DebuggerConsole.h` | caution | 17 | 89 | C ABI | Pointers and manual memory (3); Null references (1) |
| 0 | `src/platform/qt/MemoryDump.h` | caution | 21 | 89 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/MemorySearch.h` | caution | 26 | 89 | C ABI | Null references (1) |
| 0 | `src/platform/qt/GameBoy.h` | ready | 14 | 88 | C ABI | - |
| 0 | `src/platform/qt/RotatedHeaderView.h` | caution | 12 | 87 | C ABI | Pointers and manual memory (2); Null references (1) |
| 0 | `src/platform/qt/DolphinConnector.h` | caution | 21 | 85 | C ABI | Pointers and manual memory (3); Null references (1) |
| 0 | `src/platform/qt/LogWidget.h` | caution | 24 | 85 | C ABI | Pointers and manual memory (3); Null references (1) |
| 0 | `src/platform/qt/ROMInfo.h` | caution | 14 | 85 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/HistoryLineEdit.h` | caution | 27 | 82 | C ABI | Pointers and manual memory (4); Null references (2) |
| 0 | `src/platform/qt/LoadSaveState.h` | caution | 46 | 81 | C ABI | Pointers and manual memory (2); Null references (1) |
| 0 | `src/platform/qt/LogView.h` | caution | 32 | 81 | C ABI | Pointers and manual memory (3); Null references (1) |
| 0 | `src/platform/qt/RegisterView.h` | caution | 25 | 81 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/ShortcutModel.h` | caution | 29 | 80 | C ABI | Pointers and manual memory (6); Null references (2) |
| 0 | `src/platform/qt/Swatch.h` | caution | 27 | 80 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/AssetTile.h` | caution | 38 | 79 | C ABI | Pointers and manual memory (4); Null references (1) |
| 0 | `src/platform/qt/GDBWindow.h` | caution | 28 | 79 | C ABI | Pointers and manual memory (10); Null references (1) |
| 0 | `src/platform/qt/PlacementControl.h` | caution | 18 | 79 | C ABI | Pointers and manual memory (1); Integer width and overflow (1) |
| 0 | `src/platform/qt/Action.h` | caution | 57 | 78 | C ABI | Pointers and manual memory (1); Null references (4) |
| 0 | `src/platform/qt/BattleChipModel.h` | caution | 40 | 78 | C ABI | Pointers and manual memory (4); Null references (1) |
| 0 | `src/platform/qt/DebuggerController.h` | caution | 27 | 78 | C ABI | Pointers and manual memory (3); Null references (1) |
| 0 | `src/platform/qt/PrinterView.h` | caution | 30 | 77 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/TilePainter.h` | caution | 29 | 77 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/AbstractUpdater.h` | caution | 32 | 76 | C ABI | Pointers and manual memory (2); Null references (1) |
| 0 | `src/platform/qt/AssetInfo.h` | caution | 20 | 75 | C ABI | Pointers and manual memory (2); Null references (1) |
| 0 | `src/platform/qt/CheatsModel.h` | caution | 32 | 75 | C ABI | Pointers and manual memory (7); Null references (1) |
| 0 | `src/platform/qt/ShaderSelector.h` | caution | 44 | 75 | C ABI | Pointers and manual memory (14); Null references (1) |
| 0 | `src/platform/qt/ColorPicker.h` | caution | 22 | 74 | C ABI | Pointers and manual memory (3); Integer width and overflow (1) |
| 0 | `src/platform/qt/IOViewer.h` | caution | 53 | 72 | C ABI | Pointers and manual memory (2); Integer width and overflow (1) |
| 0 | `src/platform/qt/CoreManager.h` | caution | 28 | 70 | C ABI | Pointers and manual memory (7); Null references (2) |
| 0 | `src/platform/qt/Log.h` | caution | 37 | 70 | C ABI | Pointers and manual memory (6); Integer width and overflow (5) |
| 0 | `src/platform/qt/VFileDevice.h` | caution | 35 | 70 | C ABI | Pointers and manual memory (15); Null references (4) |
| 0 | `src/platform/qt/VideoDumper.h` | caution | 53 | 70 | C ABI | Pointers and manual memory (1); Null references (2) |
| 0 | `src/platform/qt/MessagePainter.h` | caution | 36 | 69 | C ABI | Pointers and manual memory (2); Null references (1) |
| 0 | `src/platform/qt/AudioDevice.h` | caution | 35 | 66 | C ABI | Pointers and manual memory (5); Null references (1) |
| 0 | `src/platform/qt/SensorView.h` | caution | 36 | 65 | C ABI | Pointers and manual memory (5); Null references (2) |
| 0 | `src/platform/qt/ForwarderGenerator.h` | caution | 46 | 59 | C ABI | Pointers and manual memory (1); Null references (1) |
| 0 | `src/platform/qt/MemoryModel.h` | caution | 73 | 59 | C ABI | Pointers and manual memory (2); Null references (2) |
| 0 | `src/platform/qt/GBAKeyEditor.h` | caution | 67 | 55 | C ABI | Pointers and manual memory (21); Null references (4) |
| 0 | `src/platform/qt/AssetView.h` | keep | 58 | 49 | C ABI | Platform-specific C (asm, volatile, bitfields, packing) (6); Pointers and manual memory (4) |
| 0 | `src/platform/qt/MultiplayerController.h` | caution | 74 | 49 | C ABI | Pointers and manual memory (6) |
| 0 | `src/platform/qt/VideoProxy.h` | caution | 65 | 45 | C ABI | Pointers and manual memory (9); Null references (1) |
| 0 | `src/platform/qt/utils.h` | caution | 118 | 40 | C ABI | Pointers and manual memory (4); Division and modulo (6) |
| 0 | `src/platform/qt/library/` | caution | 191 | 12 | C ABI | Pointers and manual memory (16); Null references (6) |
| 0 | `src/platform/qt/scripting/` | caution | 238 | 7 | C ABI | Pointers and manual memory (41); Null references (10) |
| 1 | `src/platform/qt/BattleChipUpdater.h` | caution | 12 | 98 | C ABI | Null references (1) |
| 1 | `src/platform/qt/GBAOverride.h` | caution | 13 | 92 | C ABI | Pointers and manual memory (1) |
| 1 | `src/platform/qt/GBOverride.h` | caution | 12 | 92 | C ABI | Pointers and manual memory (1) |
| 1 | `src/platform/qt/ForwarderGenerator3DS.h` | caution | 35 | 89 | C ABI | Integer width and overflow (1) |
| 1 | `src/platform/qt/GDBController.h` | caution | 29 | 89 | C ABI | Pointers and manual memory (1); Null references (1) |
| 1 | `src/platform/qt/MapView.h` | caution | 36 | 89 | C ABI | Pointers and manual memory (1); Null references (1) |
| 1 | `src/platform/qt/TileView.h` | caution | 29 | 89 | C ABI | Pointers and manual memory (1); Null references (1) |
| 1 | `src/platform/qt/ForwarderGeneratorVita.h` | caution | 20 | 88 | C ABI | Pointers and manual memory (4); Integer width and overflow (1) |
| 1 | `src/platform/qt/ObjView.h` | caution | 36 | 85 | C ABI | Pointers and manual memory (1); Null references (1) |
| 1 | `src/platform/qt/PaletteView.h` | caution | 22 | 85 | C ABI | Pointers and manual memory (1); Null references (1) |
| 1 | `src/platform/qt/GIFView.h` | caution | 32 | 81 | C ABI | Pointers and manual memory (3); Null references (1) |
| 1 | `src/platform/qt/CheatsView.h` | caution | 29 | 77 | C ABI | Pointers and manual memory (2); Null references (2) |
| 1 | `src/platform/qt/ForwarderController.h` | caution | 53 | 77 | C ABI | Pointers and manual memory (2); Null references (1) |
| 1 | `src/platform/qt/ApplicationUpdater.h` | caution | 45 | 75 | C ABI | Pointers and manual memory (3); Null references (1) |
| 1 | `src/platform/qt/BattleChipView.h` | caution | 38 | 74 | C ABI | Pointers and manual memory (4); Null references (2) |
| 1 | `src/platform/qt/OverrideView.h` | caution | 39 | 73 | C ABI | Pointers and manual memory (3); Null references (1) |
| 1 | `src/platform/qt/Display.h` | caution | 86 | 64 | C ABI | Pointers and manual memory (6); Null references (2) |
| 1 | `src/platform/qt/DebuggerConsoleController.h` | caution | 46 | 63 | C ABI | Pointers and manual memory (20); Null references (1) |
| 1 | `src/platform/qt/ActionMapper.h` | caution | 64 | 55 | C ABI | Pointers and manual memory (5); Integer width and overflow (1) |
| 1 | `src/platform/qt/FrameView.h` | caution | 91 | 45 | C ABI | Pointers and manual memory (6); Null references (4) |
| 1 | `src/platform/qt/ConfigController.h` | caution | 101 | 25 | C ABI | Pointers and manual memory (36); Null references (6) |
| 1 | `src/platform/qt/CoreController.h` | caution | 267 | 0 | C ABI | Pointers and manual memory (22); Null references (7) |
| 2 | `src/platform/qt/ForwarderView.h` | caution | 30 | 81 | C ABI | Pointers and manual memory (3); Null references (1) |
| 2 | `src/platform/qt/AudioProcessor.h` | caution | 38 | 77 | C ABI | Pointers and manual memory (2); Null references (2) |
| 2 | `src/platform/qt/MemoryAccessLogView.h` | caution | 30 | 77 | C ABI | Pointers and manual memory (1); Null references (1) |
| 2 | `src/platform/qt/ReportView.h` | caution | 49 | 69 | C ABI | Pointers and manual memory (6); Null references (1) |
| 2 | `src/platform/qt/VideoView.h` | caution | 93 | 69 | C ABI | Pointers and manual memory (6); Null references (4) |
| 2 | `src/platform/qt/SaveConverter.h` | caution | 82 | 68 | C ABI | Pointers and manual memory (1); Null references (1) |
| 2 | `src/platform/qt/DisplayQt.h` | caution | 62 | 65 | C ABI | Pointers and manual memory (7); Null references (4) |
| 2 | `src/platform/qt/MemoryAccessLogController.h` | caution | 60 | 65 | C ABI | Pointers and manual memory (3); Null references (2) |
| 2 | `src/platform/qt/GBAApp.h` | caution | 98 | 25 | C ABI | Pointers and manual memory (24); Null references (2) |
| 2 | `src/platform/qt/input/` | caution | 293 | 22 | C ABI | Pointers and manual memory (25); Null references (10) |
| 2 | `src/platform/qt/DisplayGL.h` | caution | 204 | 0 | C ABI | Pointers and manual memory (16); Null references (6) |
| 3 | `src/platform/qt/AudioProcessorSDL.h` | caution | 24 | 93 | C ABI | Pointers and manual memory (1); Null references (1) |
| 3 | `src/platform/qt/AudioProcessorDummy.h` | caution | 28 | 89 | C ABI | Null references (1) |
| 3 | `src/platform/qt/MemoryAccessLogModel.h` | caution | 37 | 83 | C ABI | Pointers and manual memory (2) |
| 3 | `src/platform/qt/AudioProcessorQt.h` | caution | 35 | 81 | C ABI | Pointers and manual memory (1); Null references (1) |
| 3 | `src/platform/qt/InputProfile.h` | caution | 76 | 79 | C ABI | Pointers and manual memory (5) |
| 3 | `src/platform/qt/ShortcutView.h` | caution | 31 | 79 | C ABI | Pointers and manual memory (6); Null references (4) |
| 3 | `src/platform/qt/KeyEditor.h` | caution | 47 | 78 | C ABI | Pointers and manual memory (5); Null references (1) |
| 3 | `src/platform/qt/LogController.h` | caution | 60 | 55 | C ABI | Pointers and manual memory (5); Null references (1) |
| 3 | `src/platform/qt/ShortcutController.h` | caution | 98 | 50 | C ABI | Pointers and manual memory (16); Null references (5) |
| 3 | `src/platform/qt/InputController.h` | caution | 159 | 9 | C ABI | Pointers and manual memory (22); Integer width and overflow (7) |
| 4 | `src/platform/qt/MemoryView.h` | caution | 42 | 85 | C ABI | Pointers and manual memory (2); Null references (2) |
| 4 | `src/platform/qt/LogConfigModel.h` | caution | 36 | 80 | C ABI | Pointers and manual memory (6); Null references (1) |
| 5 | `src/platform/qt/SettingsView.h` | caution | 91 | 52 | C ABI | Pointers and manual memory (19); Null references (1) |
| 6 | `src/platform/qt/Window.h` | caution | 239 | 31 | C ABI | Pointers and manual memory (21); Null references (4) |

### 12. src/platform/sdl (`src/platform/sdl`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/platform/sdl/sdl-common.h` | caution | 20 | 85 | C ABI | Reflection and prototypes (2) |
| 1 | `src/platform/sdl/sdl-audio.c` | caution | 165 | 34 | C ABI | Pointers and manual memory (34); String offsets and slicing (1) |
| 1 | `src/platform/sdl/sdl-events.c` | caution | 1142 | 0 | C ABI | Pointers and manual memory (156); String offsets and slicing (11) |
| 2 | `src/platform/sdl/gl-common.c` | caution | 418 | 0 | C ABI | Pointers and manual memory (131); Integer width and overflow (6) |
| 3 | `src/platform/sdl/gl-sdl.c` | caution | 46 | 79 | C ABI | Pointers and manual memory (14) |
| 3 | `src/platform/sdl/gles2-sdl.c` | caution | 53 | 72 | C ABI | Pointers and manual memory (14); Integer width and overflow (1) |
| 3 | `src/platform/sdl/sw-sdl1.c` | caution | 90 | 63 | C ABI | Pointers and manual memory (25); Division and modulo (1) |
| 3 | `src/platform/sdl/sw-sdl2.c` | caution | 62 | 58 | C ABI | Pointers and manual memory (24); Integer width and overflow (2) |

### 13. src/platform/switch (`src/platform/switch`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/platform/switch/gui-font.c` | caution | 405 | 17 | C ABI | Pointers and manual memory (44); Null references (27) |
| 1 | `src/platform/switch/main.c` | caution | 984 | 0 | C ABI | Pointers and manual memory (208); String offsets and slicing (5) |

### 14. src/platform/wii (`src/platform/wii`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/platform/wii/gui-font.c` | caution | 200 | 41 | C ABI | Pointers and manual memory (37); Division and modulo (24) |
| 1 | `src/platform/wii/main.c` | keep | 1712 | 0 | C ABI | Pointers and manual memory (287); String offsets and slicing (5) |

### 15. src/script (`src/script`, portable, 8 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/script/test.h` | ready | 20 | 100 | C ABI | Reflection and prototypes (3) |
| 0 | `src/script/console.c` | caution | 121 | 73 | C ABI | Pointers and manual memory (27) |
| 0 | `src/script/socket.c` | caution | 257 | 52 | C ABI | Pointers and manual memory (31); Integer width and overflow (2) |
| 0 | `src/script/canvas.c` | caution | 253 | 48 | C ABI | Pointers and manual memory (53); Division and modulo (4) |
| 0 | `src/script/image.c` | caution | 403 | 44 | C ABI | Pointers and manual memory (94); Integer width and overflow (9) |
| 0 | `src/script/stdlib.c` | caution | 274 | 37 | C ABI | Pointers and manual memory (59); Integer width and overflow (2) |
| 0 | `src/script/context.c` | caution | 430 | 30 | C ABI | Pointers and manual memory (218); String offsets and slicing (2) |
| 0 | `src/script/input.c` | keep | 544 | 25 | C ABI | Pointers and manual memory (118); String offsets and slicing (1) |
| 0 | `src/script/storage.c` | caution | 491 | 24 | C ABI | Pointers and manual memory (140); String offsets and slicing (2) |
| 0 | `src/script/engines/` | caution | 1496 | 0 | C ABI | Pointers and manual memory (268); String offsets and slicing (4) |
| 0 | `src/script/types.c` | caution | 1729 | 0 | C ABI | Pointers and manual memory (441); String offsets and slicing (7) |

### 16. src/sm83 (`src/sm83`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/sm83/sm83.c` | caution | 173 | 68 | C ABI | Pointers and manual memory (18); Integer width and overflow (1) |
| 0 | `src/sm83/isa-sm83.c` | caution | 679 | 38 | C ABI | Pointers and manual memory (6); Reflection and prototypes (35) |
| 0 | `src/sm83/decoder.c` | caution | 520 | 29 | C ABI | Pointers and manual memory (11); String offsets and slicing (5) |
| 0 | `src/sm83/debugger/` | caution | 425 | 0 | C ABI | Pointers and manual memory (154); String offsets and slicing (3) |

### 17. src/third-party/discord-rpc (`src/third-party/discord-rpc`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/discord-rpc/include/rapidjson/msinttypes/` | caution | 405 | 77 | C ABI | Reflection and prototypes (16); Division and modulo (2) |
| 0 | `src/third-party/discord-rpc/include/` | caution | 90 | 76 | C ABI | Pointers and manual memory (36) |
| 1 | `src/third-party/discord-rpc/include/rapidjson/` | keep | 9441 | 0 | C ABI | Pointers and manual memory (1297); Platform-specific C (asm, volatile, bitfields, packing) (9) |

### 18. src/third-party/discord-rpc/src (`src/third-party/discord-rpc/src`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/discord-rpc/src/connection.h` | caution | 13 | 90 | C ABI | Pointers and manual memory (3) |
| 0 | `src/third-party/discord-rpc/src/backoff.h` | caution | 34 | 87 | C ABI | Integer width and overflow (2); Clock and random numbers (1) |
| 0 | `src/third-party/discord-rpc/src/msg_queue.h` | caution | 27 | 80 | C ABI | Pointers and manual memory (4); Division and modulo (2) |
| 0 | `src/third-party/discord-rpc/src/serialization.h` | caution | 180 | 60 | C ABI | Pointers and manual memory (41); Integer width and overflow (4) |
| 1 | `src/third-party/discord-rpc/src/rpc_connection.h` | keep | 46 | 76 | C ABI | Pointers and manual memory (7); Platform-specific C (asm, volatile, bitfields, packing) (2) |

### 19. src/third-party/libpng (`src/third-party/libpng`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/libpng/contrib/pngminim/decoder/` | ready | 4 | 100 | C ABI | - |
| 0 | `src/third-party/libpng/contrib/pngminim/encoder/` | ready | 4 | 100 | C ABI | - |
| 0 | `src/third-party/libpng/contrib/pngminim/preader/` | ready | 4 | 100 | C ABI | - |
| 0 | `src/third-party/libpng/pnginfo.h` | ready | 125 | 95 | C ABI | - |
| 0 | `src/third-party/libpng/contrib/mips-msa/` | caution | 30 | 89 | C ABI | Pointers and manual memory (1); Integer width and overflow (1) |
| 0 | `src/third-party/libpng/pngdebug.h` | ready | 115 | 84 | C ABI | Reflection and prototypes (12) |
| 0 | `src/third-party/libpng/contrib/powerpc-vsx/` | caution | 44 | 80 | C ABI | Pointers and manual memory (4); String offsets and slicing (1) |
| 0 | `src/third-party/libpng/pngstruct.h` | caution | 305 | 74 | C ABI | Pointers and manual memory (4); Reflection and prototypes (10) |
| 0 | `src/third-party/libpng/contrib/arm-neon/` | caution | 165 | 68 | C ABI | Pointers and manual memory (4); Integer width and overflow (3) |
| 0 | `src/third-party/libpng/pngconf.h` | caution | 304 | 61 | C ABI | Pointers and manual memory (42); Reflection and prototypes (11) |
| 0 | `src/third-party/libpng/contrib/mips-mmi/` | keep | 97 | 60 | C ABI | Pointers and manual memory (11); String offsets and slicing (2) |
| 0 | `src/third-party/libpng/contrib/oss-fuzz/` | caution | 271 | 41 | C ABI | Pointers and manual memory (33); String offsets and slicing (1) |
| 0 | `src/third-party/libpng/example.c` | caution | 399 | 40 | C ABI | Pointers and manual memory (61); Null references (42) |
| 0 | `src/third-party/libpng/contrib/gregbook/` | caution | 4553 | 0 | C ABI | Pointers and manual memory (743); String offsets and slicing (36) |
| 0 | `src/third-party/libpng/contrib/visupng/` | caution | 971 | 0 | C ABI | Pointers and manual memory (239); String offsets and slicing (22) |
| 1 | `src/third-party/libpng/png.c` | keep | 3822 | 0 | C ABI | Pointers and manual memory (146); Platform-specific C (asm, volatile, bitfields, packing) (2) |
| 2 | `src/third-party/libpng/scripts/` | caution | 42 | 92 | C ABI | Reflection and prototypes (9) |
| 2 | `src/third-party/libpng/pngrio.c` | caution | 52 | 86 | C ABI | Pointers and manual memory (1); Null references (7) |
| 2 | `src/third-party/libpng/pngwio.c` | caution | 80 | 81 | C ABI | Pointers and manual memory (3); Null references (9) |
| 2 | `src/third-party/libpng/intel/` | caution | 261 | 74 | C ABI | Pointers and manual memory (12) |
| 2 | `src/third-party/libpng/riscv/` | keep | 169 | 74 | C ABI | Pointers and manual memory (5); Platform-specific C (asm, volatile, bitfields, packing) (2) |
| 2 | `src/third-party/libpng/pngmem.c` | caution | 165 | 65 | C ABI | Pointers and manual memory (7); Null references (28) |
| 2 | `src/third-party/libpng/loongarch/` | keep | 385 | 54 | C ABI | Pointers and manual memory (6); Platform-specific C (asm, volatile, bitfields, packing) (2) |
| 2 | `src/third-party/libpng/pngwtran.c` | caution | 429 | 49 | C ABI | Pointers and manual memory (67); Integer width and overflow (18) |
| 2 | `src/third-party/libpng/pngpread.c` | caution | 675 | 45 | C ABI | Pointers and manual memory (14); Null references (26) |
| 2 | `src/third-party/libpng/pngerror.c` | caution | 550 | 42 | C ABI | Pointers and manual memory (26); Null references (32) |
| 2 | `src/third-party/libpng/pngtrans.c` | caution | 669 | 40 | C ABI | Pointers and manual memory (74); Integer width and overflow (19) |
| 2 | `src/third-party/libpng/arm/` | keep | 459 | 31 | C ABI | Pointers and manual memory (90); Platform-specific C (asm, volatile, bitfields, packing) (4) |
| 2 | `src/third-party/libpng/mips/` | keep | 1253 | 17 | C ABI | Platform-specific C (asm, volatile, bitfields, packing) (12); Integer width and overflow (71) |
| 2 | `src/third-party/libpng/powerpc/` | keep | 639 | 15 | C ABI | Pointers and manual memory (67); Platform-specific C (asm, volatile, bitfields, packing) (3) |
| 2 | `src/third-party/libpng/pngget.c` | caution | 1106 | 12 | C ABI | Pointers and manual memory (240); Null references (220) |
| 2 | `src/third-party/libpng/contrib/tools/` | keep | 5362 | 0 | C ABI | Pointers and manual memory (491); String offsets and slicing (44) |
| 2 | `src/third-party/libpng/pngread.c` | caution | 2621 | 0 | C ABI | Pointers and manual memory (86); Null references (101) |
| 2 | `src/third-party/libpng/pngrtran.c` | caution | 3688 | 0 | C ABI | Pointers and manual memory (585); Integer width and overflow (393) |
| 2 | `src/third-party/libpng/pngrutil.c` | keep | 2997 | 0 | C ABI | Pointers and manual memory (145); Platform-specific C (asm, volatile, bitfields, packing) (5) |
| 2 | `src/third-party/libpng/pngset.c` | caution | 1432 | 0 | C ABI | Pointers and manual memory (57); String offsets and slicing (12) |
| 2 | `src/third-party/libpng/pngtest.c` | caution | 1634 | 0 | C ABI | Pointers and manual memory (165); String offsets and slicing (10) |
| 2 | `src/third-party/libpng/pngwrite.c` | caution | 1672 | 0 | C ABI | Pointers and manual memory (79); Null references (75) |
| 2 | `src/third-party/libpng/pngwutil.c` | caution | 1888 | 0 | C ABI | Pointers and manual memory (93); String offsets and slicing (9) |
| 3 | `src/third-party/libpng/contrib/libtests/` | keep | 16534 | 0 | C ABI | Pointers and manual memory (1675); String offsets and slicing (131) |

### 20. src/third-party/libpng/contrib/pngminus (`src/third-party/libpng/contrib/pngminus`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/libpng/contrib/pngminus/png2pnm.c` | caution | 285 | 45 | C ABI | Pointers and manual memory (45); Integer width and overflow (24) |
| 0 | `src/third-party/libpng/contrib/pngminus/pnm2png.c` | caution | 489 | 39 | C ABI | Pointers and manual memory (69); Integer width and overflow (15) |

### 21. src/third-party/zlib (`src/third-party/zlib`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/zlib/inffixed.h` | ready | 84 | 96 | C ABI | - |
| 0 | `src/third-party/zlib/zconf.h` | caution | 445 | 64 | C ABI | Pointers and manual memory (6); Reflection and prototypes (2) |
| 1 | `src/third-party/zlib/zlib.h` | caution | 335 | 48 | C ABI | Pointers and manual memory (75); Reflection and prototypes (12) |
| 2 | `src/third-party/zlib/compress.c` | caution | 64 | 67 | C ABI | Pointers and manual memory (22); Integer width and overflow (14) |
| 2 | `src/third-party/zlib/uncompr.c` | caution | 64 | 65 | C ABI | Pointers and manual memory (32); Integer width and overflow (11) |
| 2 | `src/third-party/zlib/gzguts.h` | caution | 154 | 64 | C ABI | Pointers and manual memory (6); Reflection and prototypes (4) |
| 3 | `src/third-party/zlib/gzclose.c` | caution | 12 | 96 | C ABI | Integer width and overflow (1); Null references (1) |
| 3 | `src/third-party/zlib/gzread.c` | caution | 434 | 43 | C ABI | Pointers and manual memory (43); Integer width and overflow (37) |
| 3 | `src/third-party/zlib/zutil.c` | caution | 228 | 36 | C ABI | Pointers and manual memory (30); Integer width and overflow (58) |
| 3 | `src/third-party/zlib/gzlib.c` | caution | 450 | 30 | C ABI | Pointers and manual memory (35); String offsets and slicing (14) |
| 3 | `src/third-party/zlib/gzwrite.c` | caution | 484 | 30 | C ABI | Pointers and manual memory (26); String offsets and slicing (7) |
| 4 | `src/third-party/zlib/adler32.c` | caution | 122 | 70 | C ABI | Pointers and manual memory (4); Integer width and overflow (12) |
| 4 | `src/third-party/zlib/crc32.c` | keep | 667 | 27 | C ABI | Pointers and manual memory (31); Platform-specific C (asm, volatile, bitfields, packing) (9) |
| 4 | `src/third-party/zlib/deflate.c` | keep | 1415 | 1 | C ABI | Pointers and manual memory (139); Platform-specific C (asm, volatile, bitfields, packing) (2) |
| 4 | `src/third-party/zlib/inffast.c` | caution | 1585 | 0 | C ABI | Pointers and manual memory (129); Integer width and overflow (175) |
| 5 | `src/third-party/zlib/infback.c` | caution | 452 | 53 | C ABI | Pointers and manual memory (18); Integer width and overflow (42) |
| 5 | `src/third-party/zlib/trees.c` | keep | 672 | 26 | C ABI | Pointers and manual memory (44); Platform-specific C (asm, volatile, bitfields, packing) (4) |

### 22. src/third-party/zlib/contrib (`src/third-party/zlib/contrib`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/zlib/contrib/iostream/` | caution | 87 | 71 | C ABI | Pointers and manual memory (18); Integer width and overflow (2) |
| 0 | `src/third-party/zlib/contrib/iostream2/` | caution | 174 | 56 | C ABI | Pointers and manual memory (20); String offsets and slicing (1) |

### 23. src/third-party/zlib/contrib/blast (`src/third-party/zlib/contrib/blast`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/zlib/contrib/blast/blast.c` | caution | 235 | 58 | C ABI | Pointers and manual memory (39); Integer width and overflow (6) |
| 1 | `src/third-party/zlib/contrib/blast/blast-test.c` | caution | 28 | 81 | C ABI | Pointers and manual memory (7); Integer width and overflow (2) |

### 24. src/third-party/zlib/contrib/crc32vx (`src/third-party/zlib/contrib/crc32vx`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/zlib/contrib/crc32vx/crc32_vx_hooks.h` | caution | 4 | 90 | C ABI | Pointers and manual memory (2) |
| 4 | `src/third-party/zlib/contrib/crc32vx/crc32_vx.c` | caution | 104 | 64 | C ABI | Pointers and manual memory (8); Integer width and overflow (49) |

### 25. src/third-party/zlib/contrib/infback9 (`src/third-party/zlib/contrib/infback9`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/zlib/contrib/infback9/inffix9.h` | ready | 97 | 96 | C ABI | - |
| 0 | `src/third-party/zlib/contrib/infback9/inflate9.h` | caution | 19 | 91 | C ABI | Pointers and manual memory (2) |
| 0 | `src/third-party/zlib/contrib/infback9/inftree9.c` | caution | 180 | 67 | C ABI | Pointers and manual memory (17); Integer width and overflow (26) |
| 1 | `src/third-party/zlib/contrib/infback9/infback9.c` | caution | 477 | 46 | C ABI | Pointers and manual memory (31); Integer width and overflow (43) |

### 26. src/third-party/zlib/contrib/iostream3 (`src/third-party/zlib/contrib/iostream3`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/zlib/contrib/iostream3/zfstream.h` | caution | 141 | 65 | C ABI | Pointers and manual memory (24); Integer width and overflow (1) |

### 27. src/third-party/zlib/contrib/minizip (`src/third-party/zlib/contrib/minizip`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/zlib/contrib/minizip/ints.h` | ready | 50 | 94 | C ABI | - |
| 0 | `src/third-party/zlib/contrib/minizip/crypt.h` | caution | 68 | 60 | C ABI | Pointers and manual memory (26); Integer width and overflow (17) |
| 1 | `src/third-party/zlib/contrib/minizip/ioapi.c` | caution | 190 | 47 | C ABI | Pointers and manual memory (22); Integer width and overflow (28) |
| 1 | `src/third-party/zlib/contrib/minizip/skipset.h` | caution | 224 | 28 | C ABI | Pointers and manual memory (47); Integer width and overflow (19) |
| 2 | `src/third-party/zlib/contrib/minizip/iowin32.c` | caution | 370 | 34 | C ABI | Pointers and manual memory (50); Null references (59) |
| 2 | `src/third-party/zlib/contrib/minizip/unzip.c` | keep | 1359 | 0 | C ABI | Pointers and manual memory (285); String offsets and slicing (2) |
| 2 | `src/third-party/zlib/contrib/minizip/zip.c` | caution | 1646 | 0 | C ABI | Pointers and manual memory (340); String offsets and slicing (7) |
| 3 | `src/third-party/zlib/contrib/minizip/mztools.c` | caution | 245 | 51 | C ABI | Pointers and manual memory (15); String offsets and slicing (2) |
| 3 | `src/third-party/zlib/contrib/minizip/minizip.c` | caution | 408 | 19 | C ABI | Pointers and manual memory (50); String offsets and slicing (7) |
| 3 | `src/third-party/zlib/contrib/minizip/miniunz.c` | caution | 539 | 10 | C ABI | Pointers and manual memory (76); String offsets and slicing (3) |

### 28. src/third-party/zlib/contrib/puff (`src/third-party/zlib/contrib/puff`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/zlib/contrib/puff/bin-writer.c` | ready | 17 | 87 | C ABI | Pointers and manual memory (3); Integer width and overflow (3) |
| 0 | `src/third-party/zlib/contrib/puff/puff.c` | caution | 352 | 59 | C ABI | Pointers and manual memory (42); Integer width and overflow (8) |
| 1 | `src/third-party/zlib/contrib/puff/pufftest.c` | caution | 125 | 55 | C ABI | Pointers and manual memory (33); Null references (12) |

### 29. src/third-party/zlib/contrib/testzlib (`src/third-party/zlib/contrib/testzlib`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/third-party/zlib/contrib/testzlib/testzlib.c` | caution | 231 | 50 | C ABI | Pointers and manual memory (49); Integer width and overflow (12) |

### 30. src/util (`src/util`, portable, 12 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `src/util/gbk-table.c` | ready | 129 | 100 | C ABI | - |
| 0 | `src/util/vector.c` | caution | 12 | 100 | C ABI | - |
| 0 | `src/util/memory.c` | ready | 8 | 90 | C ABI | Pointers and manual memory (4) |
| 0 | `src/util/crc32.c` | ready | 87 | 82 | C ABI | Pointers and manual memory (4); Integer width and overflow (1) |
| 0 | `src/util/patch.c` | caution | 15 | 82 | C ABI | Pointers and manual memory (2); Null references (2) |
| 0 | `src/util/geometry.c` | caution | 79 | 81 | C ABI | Pointers and manual memory (6); Division and modulo (2) |
| 0 | `src/util/formatting.c` | ready | 76 | 73 | C ABI | Pointers and manual memory (16); String offsets and slicing (3) |
| 0 | `src/util/gui.c` | caution | 70 | 72 | C ABI | Pointers and manual memory (16); String offsets and slicing (1) |
| 0 | `src/util/hash.c` | caution | 68 | 72 | C ABI | Pointers and manual memory (7); Integer width and overflow (16) |
| 0 | `src/util/interpolator.c` | caution | 92 | 71 | C ABI | Pointers and manual memory (15); Integer width and overflow (4) |
| 0 | `src/util/audio-buffer.c` | caution | 43 | 70 | C ABI | Pointers and manual memory (25); Division and modulo (5) |
| 0 | `src/util/audio-resampler.c` | caution | 91 | 70 | C ABI | Pointers and manual memory (19); Null references (3) |
| 0 | `src/util/patch-ips.c` | caution | 73 | 67 | C ABI | Pointers and manual memory (17); Integer width and overflow (6) |
| 0 | `src/util/ring-fifo.c` | caution | 81 | 67 | C ABI | Pointers and manual memory (17); Integer width and overflow (20) |
| 0 | `src/util/convolve.c` | caution | 170 | 63 | C ABI | Pointers and manual memory (33); Division and modulo (15) |
| 0 | `src/util/md5.c` | caution | 150 | 62 | C ABI | Pointers and manual memory (20); Integer width and overflow (5) |
| 0 | `src/util/patch-fast.c` | caution | 117 | 60 | C ABI | Pointers and manual memory (35); Integer width and overflow (7) |
| 0 | `src/util/elf-read.c` | caution | 106 | 59 | C ABI | Pointers and manual memory (42); String offsets and slicing (2) |
| 0 | `src/util/sha1.c` | caution | 204 | 56 | C ABI | Pointers and manual memory (29); Integer width and overflow (13) |
| 0 | `src/util/circle-buffer.c` | caution | 259 | 54 | C ABI | Pointers and manual memory (66); Integer width and overflow (60) |
| 0 | `src/util/text-codec.c` | caution | 179 | 50 | C ABI | Pointers and manual memory (45); Integer width and overflow (5) |
| 0 | `src/util/sfo.c` | caution | 178 | 46 | C ABI | Pointers and manual memory (62); String offsets and slicing (7) |
| 0 | `src/util/patch-ups.c` | caution | 243 | 39 | C ABI | Pointers and manual memory (51); Integer width and overflow (13) |
| 0 | `src/util/vfs.c` | caution | 326 | 24 | C ABI | Pointers and manual memory (52); String offsets and slicing (17) |
| 0 | `src/util/string.c` | caution | 654 | 18 | C ABI | Pointers and manual memory (164); String offsets and slicing (10) |
| 0 | `src/util/table.c` | caution | 612 | 11 | C ABI | Pointers and manual memory (223); String offsets and slicing (12) |
| 0 | `src/util/gui/` | caution | 923 | 0 | C ABI | Pointers and manual memory (136); String offsets and slicing (6) |
| 0 | `src/util/image.c` | caution | 982 | 0 | C ABI | Pointers and manual memory (87); Integer width and overflow (149) |
| 0 | `src/util/image/` | caution | 1005 | 0 | C ABI | Pointers and manual memory (122); String offsets and slicing (2) |
| 1 | `src/util/configuration.c` | caution | 198 | 41 | C ABI | Pointers and manual memory (120); String offsets and slicing (5) |
| 1 | `src/util/vfs/` | caution | 2003 | 0 | C ABI | Pointers and manual memory (686); String offsets and slicing (16) |

## system libraries dependencies

| Package | Units | Rust | Fit | Note |
| --- | ---: | --- | --- | --- |
| `<mgba-util/vfs.h>` | 61 | ? | unknown |  |
| `<mgba/core/core.h>` | 46 | ? | unknown |  |
| `<memory>` | 41 | ? | unknown |  |
| `<mgba-util/string.h>` | 36 | ? | unknown |  |
| `<mgba-util/memory.h>` | 30 | ? | unknown |  |
| `<mgba/internal/gba/gba.h>` | 27 | ? | unknown |  |
| `<mgba-util/common.h>` | 23 | ? | unknown |  |
| `<QObject>` | 20 | ? | unknown |  |
| `<mgba/internal/gb/gb.h>` | 20 | ? | unknown |  |
| `<QTimer>` | 17 | ? | unknown |  |
| `<mgba/internal/gba/io.h>` | 16 | ? | unknown |  |
| `<mgba/core/serialize.h>` | 15 | ? | unknown |  |
| `<QWidget>` | 14 | ? | unknown |  |
| `<mgba-util/math.h>` | 14 | ? | unknown |  |
| `<QDialog>` | 13 | ? | unknown |  |
| `<QList>` | 13 | ? | unknown |  |
| `<mgba/core/interface.h>` | 13 | ? | unknown |  |
| `<mgba/core/version.h>` | 13 | ? | unknown |  |
| `<mgba/gba/interface.h>` | 13 | ? | unknown |  |
| `<windows.h>` | 13 | ? | unknown |  |
| `<mgba/core/config.h>` | 12 | ? | unknown |  |
| `<mgba/internal/arm/macros.h>` | 12 | ? | unknown |  |
| `<mgba/internal/gb/io.h>` | 12 | ? | unknown |  |
| `<mgba/internal/sm83/sm83.h>` | 12 | ? | unknown |  |
| `<QHash>` | 11 | ? | unknown |  |
| `<mgba/core/log.h>` | 11 | ? | unknown |  |
| `<mgba-util/image/png-io.h>` | 10 | ? | unknown |  |
| `<mgba-util/vector.h>` | 10 | ? | unknown |  |
| `<mgba/core/cache-set.h>` | 10 | ? | unknown |  |
| `<mgba/core/thread.h>` | 10 | ? | unknown |  |
| `<mgba/internal/gba/input.h>` | 10 | ? | unknown |  |
| `<QVector>` | 9 | ? | unknown |  |
| `<functional>` | 9 | ? | unknown |  |
| `<mgba-util/gui/font.h>` | 9 | ? | unknown |  |
| `<mgba/core/scripting.h>` | 9 | ? | unknown |  |
| `<mgba/gb/interface.h>` | 9 | ? | unknown |  |
| `<mgba/internal/gba/serialize.h>` | 9 | ? | unknown |  |
| `<mgba/script/context.h>` | 9 | ? | unknown |  |
| `<QMutex>` | 8 | ? | unknown |  |
| `<QString>` | 8 | ? | unknown |  |
| `<mgba-util/table.h>` | 8 | ? | unknown |  |
| `<mgba/debugger/debugger.h>` | 8 | ? | unknown |  |
| `<mgba/internal/debugger/cli-debugger.h>` | 8 | ? | unknown |  |
| `<mgba/internal/gb/serialize.h>` | 8 | ? | unknown |  |
| `<QSet>` | 7 | ? | unknown |  |
| `<io.h>` | 7 | ? | unknown |  |
| `<mgba-util/configuration.h>` | 7 | ? | unknown |  |
| `<mgba-util/formatting.h>` | 7 | ? | unknown |  |
| `<mgba-util/patch.h>` | 7 | ? | unknown |  |
| `<mgba/core/cheats.h>` | 7 | ? | unknown |  |
| `<mgba/internal/debugger/symbols.h>` | 7 | ? | unknown |  |
| `<malloc.h>` | 6 | ? | unknown |  |
| `<mgba-util/crc32.h>` | 6 | ? | unknown |  |
| `<mgba-util/gui.h>` | 6 | ? | unknown |  |
| `<mgba-util/hash.h>` | 6 | ? | unknown |  |
| `<mgba/script/macros.h>` | 6 | ? | unknown |  |
| `<QImage>` | 5 | ? | unknown |  |
| `<mgba-util/audio-buffer.h>` | 5 | ? | unknown |  |
| `<mgba-util/circle-buffer.h>` | 5 | ? | unknown |  |
| `<mgba-util/gui/font-metrics.h>` | 5 | ? | unknown |  |
| `<mgba-util/gui/menu.h>` | 5 | ? | unknown |  |
| `<mgba-util/image.h>` | 5 | ? | unknown |  |
| `<mgba-util/platform/3ds/3ds-vfs.h>` | 5 | ? | unknown |  |
| `<mgba-util/socket.h>` | 5 | ? | unknown |  |
| `<mgba-util/threading.h>` | 5 | ? | unknown |  |
| `<mgba/core/sync.h>` | 5 | ? | unknown |  |
| `<mgba/feature/commandline.h>` | 5 | ? | unknown |  |
| `<mgba/feature/video-backend.h>` | 5 | ? | unknown |  |
| `<mgba/gb/core.h>` | 5 | ? | unknown |  |
| `<mgba/internal/gb/mbc.h>` | 5 | ? | unknown |  |
| `<mgba/internal/gba/dma.h>` | 5 | ? | unknown |  |
| `<mgba/internal/gba/memory.h>` | 5 | ? | unknown |  |
| `<3ds.h>` | 4 | ? | unknown |  |
| `<QAbstractItemModel>` | 4 | ? | unknown |  |
| `<QByteArray>` | 4 | ? | unknown |  |
| `<QFile>` | 4 | ? | unknown |  |
| `<QMap>` | 4 | ? | unknown |  |
| `<QPixmap>` | 4 | ? | unknown |  |
| `<QStringList>` | 4 | ? | unknown |  |
| `<array>` | 4 | ? | unknown |  |
| `<direct.h>` | 4 | ? | unknown |  |
| `<mgba-util/elf-read.h>` | 4 | ? | unknown |  |
| `<mgba-util/gui/file-select.h>` | 4 | ? | unknown |  |
| `<mgba/core/input.h>` | 4 | ? | unknown |  |
| `<mgba/core/tile-cache.h>` | 4 | ? | unknown |  |
| `<mgba/gba/core.h>` | 4 | ? | unknown |  |
| `<mgba/internal/debugger/gdb-stub.h>` | 4 | ? | unknown |  |
| `<mgba/internal/defines.h>` | 4 | ? | unknown |  |
| `<mgba/internal/gb/video.h>` | 4 | ? | unknown |  |
| `<mgba/internal/gba/renderers/cache-set.h>` | 4 | ? | unknown |  |
| `<mgba/internal/gba/video.h>` | 4 | ? | unknown |  |
| `<GLES3/gl3.h>` | 3 | ? | unknown |  |
| `<QAbstractListModel>` | 3 | ? | unknown |  |
| `<QColor>` | 3 | ? | unknown |  |
| `<QElapsedTimer>` | 3 | ? | unknown |  |
| `<QFont>` | 3 | ? | unknown |  |
| `<QQueue>` | 3 | ? | unknown |  |
| `<QSize>` | 3 | ? | unknown |  |
| `<SDL.h>` | 3 | ? | unknown |  |
| `<mgba-util/audio-resampler.h>` | 3 | ? | unknown |  |
| `<mgba-util/geometry.h>` | 3 | ? | unknown |  |
| `<mgba-util/patch/ips.h>` | 3 | ? | unknown |  |
| `<mgba/core/map-cache.h>` | 3 | ? | unknown |  |
| `<mgba/core/mem-search.h>` | 3 | ? | unknown |  |
| `<mgba/core/timing.h>` | 3 | ? | unknown |  |
| `<mgba/feature/video-logger.h>` | 3 | ? | unknown |  |
| `<mgba/internal/arm/isa-inlines.h>` | 3 | ? | unknown |  |
| `<mgba/internal/debugger/access-logger.h>` | 3 | ? | unknown |  |
| `<mgba/internal/debugger/parser.h>` | 3 | ? | unknown |  |
| `<mgba/internal/gb/memory.h>` | 3 | ? | unknown |  |
| `<mgba/internal/gb/overrides.h>` | 3 | ? | unknown |  |
| `<mgba/internal/gb/renderers/cache-set.h>` | 3 | ? | unknown |  |
| `<mgba/internal/gba/audio.h>` | 3 | ? | unknown |  |
| `<mgba/internal/gba/bios.h>` | 3 | ? | unknown |  |
| `<mgba/internal/gba/cheats.h>` | 3 | ? | unknown |  |
| `<mgba/internal/gba/sio.h>` | 3 | ? | unknown |  |
| `<mgba/internal/sm83/debugger/debugger.h>` | 3 | ? | unknown |  |
| `<mgba/script.h>` | 3 | ? | unknown |  |
| `<mgba/script/base.h>` | 3 | ? | unknown |  |
| `<mgba/script/console.h>` | 3 | ? | unknown |  |
| `<mgba/script/types.h>` | 3 | ? | unknown |  |
| `<psp2/io/stat.h>` | 3 | ? | unknown |  |
| `<psp2/kernel/threadmgr.h>` | 3 | ? | unknown |  |
| `<switch.h>` | 3 | ? | unknown |  |
| `<sys/time.h>` | 3 | ? | unknown |  |
| `<3ds/gpu/gx.h>` | 2 | ? | unknown |  |
| `<QDateTime>` | 2 | ? | unknown |  |
| `<QLineEdit>` | 2 | ? | unknown |  |
| `<QPointer>` | 2 | ? | unknown |  |
| `<QReadWriteLock>` | 2 | ? | unknown |  |
| `<QStaticText>` | 2 | ? | unknown |  |
| `<QVariant>` | 2 | ? | unknown |  |
| `<QWaitCondition>` | 2 | ? | unknown |  |
| `<algorithm>` | 2 | ? | unknown |  |
| `<elf.h>` | 2 | ? | unknown |  |
| `<epoxy/gl.h>` | 2 | ? | unknown |  |
| `<mgba-util/convolve.h>` | 2 | ? | unknown |  |
| `<mgba-util/md5.h>` | 2 | ? | unknown |  |
| `<mgba-util/patch/fast.h>` | 2 | ? | unknown |  |
| `<mgba-util/platform/psp2/sce-vfs.h>` | 2 | ? | unknown |  |
| `<mgba-util/ring-fifo.h>` | 2 | ? | unknown |  |
| `<mgba-util/sha1.h>` | 2 | ? | unknown |  |
| `<mgba-util/text-codec.h>` | 2 | ? | unknown |  |
| `<mgba/core/library.h>` | 2 | ? | unknown |  |
| `<mgba/core/lockstep.h>` | 2 | ? | unknown |  |
| `<mgba/feature/proxy-backend.h>` | 2 | ? | unknown |  |
| `<mgba/feature/updater.h>` | 2 | ? | unknown |  |
| `<mgba/flags.h>` | 2 | ? | unknown |  |
| `<mgba/internal/arm/debugger/debugger.h>` | 2 | ? | unknown |  |
| `<mgba/internal/arm/decoder.h>` | 2 | ? | unknown |  |
| `<mgba/internal/debugger/cli-el-backend.h>` | 2 | ? | unknown |  |
| `<mgba/internal/debugger/stack-trace.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/cheats.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/debugger/cli.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/debugger/debugger.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/debugger/symbols.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/input.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/renderers/proxy.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/renderers/software.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/sio.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/sio/lockstep.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/sio/printer.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gb/timer.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gba/cart/ereader.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gba/cart/gpio.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gba/overrides.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gba/savedata.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gba/sio/dolphin.h>` | 2 | ? | unknown |  |
| `<mgba/internal/gba/sio/lockstep.h>` | 2 | ? | unknown |  |
| `<mgba/internal/script/lua.h>` | 2 | ? | unknown |  |
| `<mgba/internal/script/socket.h>` | 2 | ? | unknown |  |
| `<mgba/internal/script/types.h>` | 2 | ? | unknown |  |
| `<mgba/internal/sm83/debugger/cli-debugger.h>` | 2 | ? | unknown |  |
| `<mgba/internal/sm83/decoder.h>` | 2 | ? | unknown |  |
| `<mgba/internal/sm83/emitter-sm83.h>` | 2 | ? | unknown |  |
| `<mgba/internal/sm83/isa-sm83.h>` | 2 | ? | unknown |  |
| `<mgba/script/canvas.h>` | 2 | ? | unknown |  |
| `<mgba/script/input.h>` | 2 | ? | unknown |  |
| `<mgba/script/storage.h>` | 2 | ? | unknown |  |
| `<psp2/kernel/processmgr.h>` | 2 | ? | unknown |  |
| `<shlwapi.h>` | 2 | ? | unknown |  |
| `<strsafe.h>` | 2 | ? | unknown |  |
| `<sys/iosupport.h>` | 2 | ? | unknown |  |
| `<utime.h>` | 2 | ? | unknown |  |
| `<vita2d.h>` | 2 | ? | unknown |  |
| `<3ds/archive.h>` | 1 | ? | unknown |  |
| `<3ds/gpu/gpu.h>` | 1 | ? | unknown |  |
| `<3ds/thread.h>` | 1 | ? | unknown |  |
| `<CoreFoundation/CFBundle.h>` | 1 | ? | unknown |  |
| `<CoreFoundation/CFString.h>` | 1 | ? | unknown |  |
| `<CoreFoundation/CFURL.h>` | 1 | ? | unknown |  |
| `<EGL/egl.h>` | 1 | ? | unknown |  |
| `<FT_FREETYPE_H>` | 1 | ? | unknown |  |
| `<FT_MODULE_H>` | 1 | ? | unknown |  |
| `<FT_STROKER_H>` | 1 | ? | unknown |  |
| `<FindDirectory.h>` | 1 | ? | unknown |  |
| `<GL/gl.h>` | 1 | ? | unknown |  |
| `<GL/glext.h>` | 1 | ? | unknown |  |
| `<GLES2/gl2.h>` | 1 | ? | unknown |  |
| `<GLES3/gl31.h>` | 1 | ? | unknown |  |
| `<OS.h>` | 1 | ? | unknown |  |
| `<OpenGL/gl.h>` | 1 | ? | unknown |  |
| `<OpenGL/gl3.h>` | 1 | ? | unknown |  |
| `<PNG_ZLIB_HEADER>` | 1 | ? | unknown |  |
| `<QAbstractButton>` | 1 | ? | unknown |  |
| `<QAbstractScrollArea>` | 1 | ? | unknown |  |
| `<QAbstractVideoSurface>` | 1 | ? | unknown |  |
| `<QAction>` | 1 | ? | unknown |  |
| `<QApplication>` | 1 | ? | unknown |  |
| `<QAtomicInt>` | 1 | ? | unknown |  |
| `<QAtomicInteger>` | 1 | ? | unknown |  |
| `<QAudioFormat>` | 1 | ? | unknown |  |
| `<QAudioOutput>` | 1 | ? | unknown |  |
| `<QAudioSink>` | 1 | ? | unknown |  |
| `<QBitmap>` | 1 | ? | unknown |  |
| `<QCamera>` | 1 | ? | unknown |  |
| `<QDataStream>` | 1 | ? | unknown |  |
| `<QEvent>` | 1 | ? | unknown |  |
| `<QFileDevice>` | 1 | ? | unknown |  |
| `<QFileDialog>` | 1 | ? | unknown |  |
| `<QFileInfo>` | 1 | ? | unknown |  |
| `<QGroupBox>` | 1 | ? | unknown |  |
| `<QHeaderView>` | 1 | ? | unknown |  |
| `<QHostAddress>` | 1 | ? | unknown |  |
| `<QIODevice>` | 1 | ? | unknown |  |
| `<QIcon>` | 1 | ? | unknown |  |
| `<QKeySequence>` | 1 | ? | unknown |  |
| `<QLabel>` | 1 | ? | unknown |  |
| `<QListWidget>` | 1 | ? | unknown |  |
| `<QLoggingCategory>` | 1 | ? | unknown |  |
| `<QMainWindow>` | 1 | ? | unknown |  |
| `<QMediaCaptureSession>` | 1 | ? | unknown |  |
| `<QMenu>` | 1 | ? | unknown |  |
| `<QMouseEvent>` | 1 | ? | unknown |  |
| `<QMultiMap>` | 1 | ? | unknown |  |
| `<QNetworkAccessManager>` | 1 | ? | unknown |  |
| `<QNetworkReply>` | 1 | ? | unknown |  |
| `<QOffscreenSurface>` | 1 | ? | unknown |  |
| `<QOpenGLContext>` | 1 | ? | unknown |  |
| `<QOpenGLShaderProgram>` | 1 | ? | unknown |  |
| `<QOpenGLVertexArrayObject>` | 1 | ? | unknown |  |
| `<QOpenGLWidget>` | 1 | ? | unknown |  |
| `<QPainter>` | 1 | ? | unknown |  |
| `<QPair>` | 1 | ? | unknown |  |
| `<QPicture>` | 1 | ? | unknown |  |
| `<QPlainTextEdit>` | 1 | ? | unknown |  |
| `<QProcess>` | 1 | ? | unknown |  |
| `<QRect>` | 1 | ? | unknown |  |
| `<QRunnable>` | 1 | ? | unknown |  |
| `<QSettings>` | 1 | ? | unknown |  |
| `<QStackedWidget>` | 1 | ? | unknown |  |
| `<QStringListModel>` | 1 | ? | unknown |  |
| `<QStyledItemDelegate>` | 1 | ? | unknown |  |
| `<QTextCursor>` | 1 | ? | unknown |  |
| `<QTextDocument>` | 1 | ? | unknown |  |
| `<QTextStream>` | 1 | ? | unknown |  |
| `<QThread>` | 1 | ? | unknown |  |
| `<QThreadPool>` | 1 | ? | unknown |  |
| `<QTreeView>` | 1 | ? | unknown |  |
| `<QUrl>` | 1 | ? | unknown |  |
| `<QValidator>` | 1 | ? | unknown |  |
| `<QVideoFrame>` | 1 | ? | unknown |  |
| `<QVideoFrameFormat>` | 1 | ? | unknown |  |
| `<QVideoSink>` | 1 | ? | unknown |  |
| `<QVideoSurfaceFormat>` | 1 | ? | unknown |  |
| `<QtDebug>` | 1 | ? | unknown |  |
| `<X11/Xlib.h>` | 1 | ? | unknown |  |
| `<X11/Xos.h>` | 1 | ? | unknown |  |
| `<X11/Xutil.h>` | 1 | ? | unknown |  |
| `<X11/keysym.h>` | 1 | ? | unknown |  |
| `<alloc.h>` | 1 | ? | unknown |  |
| `<arm64_neon.h>` | 1 | ? | unknown |  |
| `<arm_neon.h>` | 1 | ? | unknown |  |
| `<asm/hwcap.h>` | 1 | ? | unknown |  |
| `<atomic>` | 1 | ? | unknown |  |
| `<citro3d.h>` | 1 | ? | unknown |  |
| `<commdlg.h>` | 1 | ? | unknown |  |
| `<conio.h>` | 1 | ? | unknown |  |
| `<cpu-features.h>` | 1 | ? | unknown |  |
| `<crtdbg.h>` | 1 | ? | unknown |  |
| `<fstream.h>` | 1 | ? | unknown |  |
| `<ft2build.h>` | 1 | ? | unknown |  |
| `<gba_types.h>` | 1 | ? | unknown |  |
| `<immintrin.h>` | 1 | ? | unknown |  |
| `<istream>` | 1 | ? | unknown |  |
| `<jemalloc/jemalloc.h>` | 1 | ? | unknown |  |
| `<json.h>` | 1 | ? | unknown |  |
| `<lauxlib.h>` | 1 | ? | unknown |  |
| `<libavresample/avresample.h>` | 1 | ? | unknown |  |
| `<lualib.h>` | 1 | ? | unknown |  |
| `<malloc/malloc.h>` | 1 | ? | unknown |  |
| `<malloc_np.h>` | 1 | ? | unknown |  |
| `<mgba-util/dllexports.h>` | 1 | ? | unknown |  |
| `<mgba-util/image/export.h>` | 1 | ? | unknown |  |
| `<mgba-util/interpolator.h>` | 1 | ? | unknown |  |
| `<mgba-util/patch/ups.h>` | 1 | ? | unknown |  |
| `<mgba-util/platform/3ds/threading.h>` | 1 | ? | unknown |  |
| `<mgba-util/platform/posix/threading.h>` | 1 | ? | unknown |  |
| `<mgba-util/platform/psp2/threading.h>` | 1 | ? | unknown |  |
| `<mgba-util/platform/switch/threading.h>` | 1 | ? | unknown |  |
| `<mgba-util/platform/windows/getopt.h>` | 1 | ? | unknown |  |
| `<mgba-util/platform/windows/threading.h>` | 1 | ? | unknown |  |
| `<mgba.h>` | 1 | ? | unknown |  |
| `<mgba/core/bitmap-cache.h>` | 1 | ? | unknown |  |
| `<mgba/core/directories.h>` | 1 | ? | unknown |  |
| `<mgba/core/rewind.h>` | 1 | ? | unknown |  |
| `<mgba/feature/thread-proxy.h>` | 1 | ? | unknown |  |
| `<mgba/internal/arm/arm.h>` | 1 | ? | unknown |  |
| `<mgba/internal/arm/debugger/cli-debugger.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gb/audio.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/cart/matrix.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/cart/unlicensed.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/debugger/cli.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/renderers/common.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/renderers/gl.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/renderers/proxy.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/renderers/video-software.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/sharkport.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/sio/gbp.h>` | 1 | ? | unknown |  |
| `<mgba/internal/gba/timer.h>` | 1 | ? | unknown |  |
| `<mgba/internal/sm83/debugger/memory-debugger.h>` | 1 | ? | unknown |  |
| `<minizip/unzip.h>` | 1 | ? | unknown |  |
| `<minizip/zip.h>` | 1 | ? | unknown |  |
| `<ogc/tpl.h>` | 1 | ? | unknown |  |
| `<ostream>` | 1 | ? | unknown |  |
| `<pc.h>` | 1 | ? | unknown |  |
| `<pixman.h>` | 1 | ? | unknown |  |
| `<process.h>` | 1 | ? | unknown |  |
| `<psp2/appmgr.h>` | 1 | ? | unknown |  |
| `<psp2/apputil.h>` | 1 | ? | unknown |  |
| `<psp2/ctrl.h>` | 1 | ? | unknown |  |
| `<psp2/display.h>` | 1 | ? | unknown |  |
| `<psp2/ime_dialog.h>` | 1 | ? | unknown |  |
| `<psp2/io/dirent.h>` | 1 | ? | unknown |  |
| `<psp2/kernel/sysmem.h>` | 1 | ? | unknown |  |
| `<psp2/photoexport.h>` | 1 | ? | unknown |  |
| `<psp2/power.h>` | 1 | ? | unknown |  |
| `<psp2/rtc.h>` | 1 | ? | unknown |  |
| `<psp2/sysmodule.h>` | 1 | ? | unknown |  |
| `<psp2/system_param.h>` | 1 | ? | unknown |  |
| `<psp2/touch.h>` | 1 | ? | unknown |  |
| `<psp2/types.h>` | 1 | ? | unknown |  |
| `<pthread_np.h>` | 1 | ? | unknown |  |
| `<random>` | 1 | ? | unknown |  |
| `<shlobj.h>` | 1 | ? | unknown |  |
| `<stdatomic.h>` | 1 | ? | unknown |  |
| `<strstream.h>` | 1 | ? | unknown |  |
| `<switch/kernel/mutex.h>` | 1 | ? | unknown |  |
| `<switch/kernel/thread.h>` | 1 | ? | unknown |  |
| `<synchapi.h>` | 1 | ? | unknown |  |
| `<sys/auxv.h>` | 1 | ? | unknown |  |
| `<sys/ioctl.h>` | 1 | ? | unknown |  |
| `<termio.h>` | 1 | ? | unknown |  |
| `<tex3ds.h>` | 1 | ? | unknown |  |
| `<unixio.h>` | 1 | ? | unknown |  |
| `<vecintrin.h>` | 1 | ? | unknown |  |
| `<vector>` | 1 | ? | unknown |  |
| `<zconf.h>` | 1 | ? | unknown |  |
| `<zip.h>` | 1 | ? | unknown |  |
| `<libswscale/swscale.h>` | 2 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavcodec/avcodec.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavcodec/bsf.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavcodec/version.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavfilter/buffersink.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavfilter/buffersrc.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavformat/avformat.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavutil/buffer.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavutil/imgutils.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavutil/mathematics.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavutil/opt.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libavutil/version.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<libswresample/swresample.h>` | 1 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<fcntl.h>` | 14 | std::fs, std::process, libc | good |  |
| `<sys/stat.h>` | 9 | std::fs, std::process, libc | good |  |
| `<unistd.h>` | 7 | std::fs, std::process, libc | good |  |
| `<zlib.h>` | 6 | flate2 | good |  |
| `<sys/types.h>` | 3 | std::fs, std::process, libc | good |  |
| `<png.h>` | 2 | png, jpeg-decoder | good |  |
| `<pthread.h>` | 2 | std::thread | good |  |
| `<sqlite3.h>` | 2 | rusqlite | good |  |
| `<sys/mman.h>` | 2 | memmap2 | good |  |
| `<dirent.h>` | 1 | std::fs, std::process, libc | good |  |
| `<getopt.h>` | 1 | clap | good |  |

## Risk guide

- **String offsets and slicing** (High): Rust slices strings at UTF-8 byte offsets that fall on character boundaries. Convert offsets from the source's indexing units as needed and test with non-ASCII text.
- **Exceptions** (Low): Represent source exceptions with `Result`. Preserve the original exception type and message when errors cross the bridge.
- **Reflection and prototypes** (Medium): Proxy, Reflect, Symbol and prototype tricks need a redesign, not a translation.
- **Integer width and overflow** (Medium): Python ints never overflow; C, Go and Java ints wrap or are undefined on overflow. Pick i64, i128 or a bignum crate deliberately, and use wrapping_* where the source wraps.
- **Division and modulo** (Medium): C integer `/` and `%` truncate toward zero and the remainder takes the sign of the dividend, like Rust: do not add a floor correction or switch to `div_euclid`, each changes some results when an operand is negative. Integer division by zero and `INT_MIN / -1` (also `INT_MIN % -1`) are undefined behavior in C, and Rust panics on them: check the divisor first, or use `checked_div` and `checked_rem`. A `short` or `char` divides as `int`: widen it first.
- **Pointers and manual memory** (High): Pointer arithmetic and manual memory become slices, indices and owned types. Code that exposes pointers across the boundary needs `unsafe`, isolated and explained.
- **Concurrency** (Medium): Threads, goroutines and locks need a design in Rust (channels, Send/Sync), not a line-by-line translation; keep concurrency in the caller where possible.
- **Null references** (Medium): Any reference may be null in the source: decide per parameter whether it is `Option` and what null means, instead of mapping every value to `Option`.
- **Platform-specific C (asm, volatile, bitfields, packing)** (High): This C depends on its target: register access, memory layout, the compiler's type sizes or its assembly. A recording on this machine says nothing about the target, and battle-tested driver or firmware code gains little from a rewrite: keep it in C and port the portable logic around it.
- **Clock and random numbers** (Low): Results that depend on the time or on random numbers differ on every run, so a recording cannot pin them down, and `record` cannot fix the clock or the seed of a C original. `bridge` keeps a function that takes nothing and reads the clock or randomness in C, since its one recorded case is one moment. For the others, pass the time and the seed in as parameters, so the same arguments give the same result in the original and in the port.
- **State outside the arguments (globals, environment)** (Medium): A function that reads or changes a module, package or global variable, or reads the environment, does not depend on its arguments alone: a port owns a second copy of the variable (other code of the source module no longer sees its changes) and a recording holds this machine's value. `bridge` keeps such an export in the source language; port it together with the state, or pass the state in as a parameter.

## Whole app

Shape: **cli**.

| Entry point | Kind | Found from |
| --- | --- | --- |
| `src/platform/3ds/main.c` | cli | `int main(` at src/platform/3ds/main.c:829 |
| `src/platform/example/client-server/client.c` | cli | `int main(` at src/platform/example/client-server/client.c:15 |
| `src/platform/example/client-server/server.c` | cli | `int main(` at src/platform/example/client-server/server.c:13 |
| `src/platform/headless-main.c` | cli | `int main(` at src/platform/headless-main.c:73 |
| `src/platform/psp2/main.c` | cli | `int main(` at src/platform/psp2/main.c:156 |
| `src/platform/psp2/perf.c` | cli | `int main(` at src/platform/psp2/perf.c:49 |
| `src/platform/sdl/main.c` | cli | `int main(` at src/platform/sdl/main.c:47 |
| `src/platform/switch/main.c` | cli | `int main(` at src/platform/switch/main.c:842 |
| `src/platform/wii/main.c` | cli | `int main(` at src/platform/wii/main.c:258 |
| `src/third-party/libpng/contrib/gregbook/rpng-x.c` | cli | `int main(` at src/third-party/libpng/contrib/gregbook/rpng-x.c:165 |
| `src/third-party/libpng/contrib/gregbook/rpng2-x.c` | cli | `int main(` at src/third-party/libpng/contrib/gregbook/rpng2-x.c:310 |
| `src/third-party/libpng/contrib/gregbook/wpng.c` | cli | `int main(` at src/third-party/libpng/contrib/gregbook/wpng.c:155 |
| `src/third-party/libpng/contrib/libtests/fakepng.c` | cli | `int
main(` at src/third-party/libpng/contrib/libtests/fakepng.c:57 |
| `src/third-party/libpng/contrib/libtests/makepng.c` | cli | `int
main(` at src/third-party/libpng/contrib/libtests/makepng.c:1684 |
| `src/third-party/libpng/contrib/libtests/pnggetset.c` | cli | `int
main(` at src/third-party/libpng/contrib/libtests/pnggetset.c:776 |
| `src/third-party/libpng/contrib/libtests/pngimage.c` | cli | `int
main(` at src/third-party/libpng/contrib/libtests/pngimage.c:1592 |
| `src/third-party/libpng/contrib/libtests/pngstest.c` | cli | `int
main(` at src/third-party/libpng/contrib/libtests/pngstest.c:3528 |
| `src/third-party/libpng/contrib/libtests/pngunknown.c` | cli | `int
main(` at src/third-party/libpng/contrib/libtests/pngunknown.c:1103 |
| `src/third-party/libpng/contrib/libtests/pngvalid.c` | cli | `int
main(` at src/third-party/libpng/contrib/libtests/pngvalid.c:11557 |
| `src/third-party/libpng/contrib/libtests/readpng.c` | cli | `int
main(` at src/third-party/libpng/contrib/libtests/readpng.c:108 |
| `src/third-party/libpng/contrib/libtests/tarith.c` | cli | `int main(` at src/third-party/libpng/contrib/libtests/tarith.c:966 |
| `src/third-party/libpng/contrib/libtests/timepng.c` | cli | `int main(` at src/third-party/libpng/contrib/libtests/timepng.c:361 |
| `src/third-party/libpng/contrib/pngminus/png2pnm.c` | cli | `int main (` at src/third-party/libpng/contrib/pngminus/png2pnm.c:27 |
| `src/third-party/libpng/contrib/pngminus/pnm2png.c` | cli | `int main (` at src/third-party/libpng/contrib/pngminus/pnm2png.c:28 |
| `src/third-party/libpng/contrib/tools/checksum-icc.c` | cli | `int main(` at src/third-party/libpng/contrib/tools/checksum-icc.c:62 |
| `src/third-party/libpng/contrib/tools/cvtcolor.c` | cli | `int
main(` at src/third-party/libpng/contrib/tools/cvtcolor.c:46 |
| `src/third-party/libpng/contrib/tools/genpng.c` | cli | `int
main(` at src/third-party/libpng/contrib/tools/genpng.c:748 |
| `src/third-party/libpng/contrib/tools/makesRGB.c` | cli | `int
main(` at src/third-party/libpng/contrib/tools/makesRGB.c:73 |
| `src/third-party/libpng/contrib/tools/png-fix-itxt.c` | cli | `int
main(` at src/third-party/libpng/contrib/tools/png-fix-itxt.c:39 |
| `src/third-party/libpng/contrib/tools/pngcp.c` | cli | `int
main(` at src/third-party/libpng/contrib/tools/pngcp.c:2337 |
| `src/third-party/libpng/contrib/tools/pngfix.c` | cli | `int
main(` at src/third-party/libpng/contrib/tools/pngfix.c:3846 |
| `src/third-party/libpng/example.c` | cli | `int main(` at src/third-party/libpng/example.c:46 |
| `src/third-party/libpng/pngtest.c` | cli | `int
main(` at src/third-party/libpng/pngtest.c:1830 |
| `src/third-party/zlib/contrib/blast/blast-test.c` | cli | `int main(` at src/third-party/zlib/contrib/blast/blast-test.c:23 |
| `src/third-party/zlib/contrib/minizip/miniunz.c` | cli | `int main(` at src/third-party/zlib/contrib/minizip/miniunz.c:524 |
| `src/third-party/zlib/contrib/minizip/minizip.c` | cli | `int main(` at src/third-party/zlib/contrib/minizip/minizip.c:240 |
| `src/third-party/zlib/contrib/puff/bin-writer.c` | cli | `int main(` at src/third-party/zlib/contrib/puff/bin-writer.c:9 |
| `src/third-party/zlib/contrib/puff/pufftest.c` | cli | `int main(` at src/third-party/zlib/contrib/puff/pufftest.c:91 |
| `src/third-party/zlib/contrib/testzlib/testzlib.c` | cli | `int main(` at src/third-party/zlib/contrib/testzlib/testzlib.c:145 |
| `src/third-party/zlib/crc32.c` | cli | `int main(` at src/third-party/zlib/crc32.c:449 |
| `src/third-party/zlib/inftrees.c` | cli | `int main(` at src/third-party/zlib/inftrees.c:386 |
| `src/tools/docgen.c` | cli | `int main(` at src/tools/docgen.c:513 |
| `src/tools/font-sdf.c` | cli | `int main(` at src/tools/font-sdf.c:102 |
| `src/tools/updater-main.c` | cli | `int main(` at src/tools/updater-main.c:196 |

### Every dependency

| Dependency | Declared | Used by | Rust | Fit | Note |
| --- | --- | --- | --- | --- | --- |
| `<mgba-util/vfs.h>` | no | 66 | ? | unknown |  |
| `<mgba/core/core.h>` | no | 52 | ? | unknown |  |
| `<memory>` | no | 42 | ? | unknown |  |
| `<mgba-util/string.h>` | no | 39 | ? | unknown |  |
| `<mgba-util/memory.h>` | no | 34 | ? | unknown |  |
| `<mgba/internal/gba/gba.h>` | no | 30 | ? | unknown |  |
| `<mgba-util/common.h>` | no | 26 | ? | unknown |  |
| `<mgba/internal/gb/gb.h>` | no | 22 | ? | unknown |  |
| `<QObject>` | no | 20 | ? | unknown |  |
| `<QTimer>` | no | 18 | ? | unknown |  |
| `<mgba-util/math.h>` | no | 17 | ? | unknown |  |
| `<mgba/core/serialize.h>` | no | 17 | ? | unknown |  |
| `<mgba/internal/gba/io.h>` | no | 17 | ? | unknown |  |
| `<windows.h>` | no | 16 | ? | unknown |  |
| `<QWidget>` | no | 15 | ? | unknown |  |
| `<mgba/core/interface.h>` | no | 14 | ? | unknown |  |
| `<mgba/gba/interface.h>` | no | 14 | ? | unknown |  |
| `<QDialog>` | no | 13 | ? | unknown |  |
| `<QList>` | no | 13 | ? | unknown |  |
| `<mgba/core/version.h>` | no | 13 | ? | unknown |  |
| `<mgba/internal/gb/io.h>` | no | 13 | ? | unknown |  |
| `<mgba/internal/sm83/sm83.h>` | no | 13 | ? | unknown |  |
| `<mgba/core/config.h>` | no | 12 | ? | unknown |  |
| `<mgba/core/log.h>` | no | 12 | ? | unknown |  |
| `<mgba/internal/arm/macros.h>` | no | 12 | ? | unknown |  |
| `<mgba/internal/gba/input.h>` | no | 12 | ? | unknown |  |
| `<QHash>` | no | 11 | ? | unknown |  |
| `<mgba/core/cache-set.h>` | no | 11 | ? | unknown |  |
| `<mgba-util/gui/font.h>` | no | 10 | ? | unknown |  |
| `<mgba-util/image/png-io.h>` | no | 10 | ? | unknown |  |
| `<mgba-util/table.h>` | no | 10 | ? | unknown |  |
| `<mgba-util/vector.h>` | no | 10 | ? | unknown |  |
| `<mgba/core/scripting.h>` | no | 10 | ? | unknown |  |
| `<mgba/core/thread.h>` | no | 10 | ? | unknown |  |
| `<mgba/internal/arm/isa-inlines.h>` | no | 10 | ? | unknown |  |
| `<mgba/internal/gba/serialize.h>` | no | 10 | ? | unknown |  |
| `<mgba/script/context.h>` | no | 10 | ? | unknown |  |
| `<QVector>` | no | 9 | ? | unknown |  |
| `<functional>` | no | 9 | ? | unknown |  |
| `<malloc.h>` | no | 9 | ? | unknown |  |
| `<mgba-util/patch.h>` | no | 9 | ? | unknown |  |
| `<mgba/gb/interface.h>` | no | 9 | ? | unknown |  |
| `<mgba/internal/debugger/cli-debugger.h>` | no | 9 | ? | unknown |  |
| `<mgba/internal/debugger/symbols.h>` | no | 9 | ? | unknown |  |
| `<QMutex>` | no | 8 | ? | unknown |  |
| `<QString>` | no | 8 | ? | unknown |  |
| `<mgba-util/crc32.h>` | no | 8 | ? | unknown |  |
| `<mgba-util/gui.h>` | no | 8 | ? | unknown |  |
| `<mgba/core/cheats.h>` | no | 8 | ? | unknown |  |
| `<mgba/debugger/debugger.h>` | no | 8 | ? | unknown |  |
| `<mgba/internal/gb/serialize.h>` | no | 8 | ? | unknown |  |
| `<QSet>` | no | 7 | ? | unknown |  |
| `<io.h>` | no | 7 | ? | unknown |  |
| `<mgba-util/configuration.h>` | no | 7 | ? | unknown |  |
| `<mgba-util/formatting.h>` | no | 7 | ? | unknown |  |
| `<mgba-util/circle-buffer.h>` | no | 6 | ? | unknown |  |
| `<mgba-util/gui/menu.h>` | no | 6 | ? | unknown |  |
| `<mgba-util/hash.h>` | no | 6 | ? | unknown |  |
| `<mgba-util/threading.h>` | no | 6 | ? | unknown |  |
| `<mgba/internal/arm/decoder.h>` | no | 6 | ? | unknown |  |
| `<mgba/internal/gb/mbc.h>` | no | 6 | ? | unknown |  |
| `<mgba/script/macros.h>` | no | 6 | ? | unknown |  |
| `<QImage>` | no | 5 | ? | unknown |  |
| `<mgba-util/audio-buffer.h>` | no | 5 | ? | unknown |  |
| `<mgba-util/audio-resampler.h>` | no | 5 | ? | unknown |  |
| `<mgba-util/elf-read.h>` | no | 5 | ? | unknown |  |
| `<mgba-util/gui/file-select.h>` | no | 5 | ? | unknown |  |
| `<mgba-util/gui/font-metrics.h>` | no | 5 | ? | unknown |  |
| `<mgba-util/image.h>` | no | 5 | ? | unknown |  |
| `<mgba-util/platform/3ds/3ds-vfs.h>` | no | 5 | ? | unknown |  |
| `<mgba-util/socket.h>` | no | 5 | ? | unknown |  |
| `<mgba/core/sync.h>` | no | 5 | ? | unknown |  |
| `<mgba/feature/commandline.h>` | no | 5 | ? | unknown |  |
| `<mgba/feature/video-backend.h>` | no | 5 | ? | unknown |  |
| `<mgba/gb/core.h>` | no | 5 | ? | unknown |  |
| `<mgba/gba/core.h>` | no | 5 | ? | unknown |  |
| `<mgba/internal/defines.h>` | no | 5 | ? | unknown |  |
| `<mgba/internal/gb/video.h>` | no | 5 | ? | unknown |  |
| `<mgba/internal/gba/dma.h>` | no | 5 | ? | unknown |  |
| `<mgba/internal/gba/memory.h>` | no | 5 | ? | unknown |  |
| `<3ds.h>` | no | 4 | ? | unknown |  |
| `<QAbstractItemModel>` | no | 4 | ? | unknown |  |
| `<QByteArray>` | no | 4 | ? | unknown |  |
| `<QFile>` | no | 4 | ? | unknown |  |
| `<QMap>` | no | 4 | ? | unknown |  |
| `<QPixmap>` | no | 4 | ? | unknown |  |
| `<QStringList>` | no | 4 | ? | unknown |  |
| `<array>` | no | 4 | ? | unknown |  |
| `<direct.h>` | no | 4 | ? | unknown |  |
| `<mgba/core/input.h>` | no | 4 | ? | unknown |  |
| `<mgba/core/tile-cache.h>` | no | 4 | ? | unknown |  |
| `<mgba/core/timing.h>` | no | 4 | ? | unknown |  |
| `<mgba/internal/arm/arm.h>` | no | 4 | ? | unknown |  |
| `<mgba/internal/arm/debugger/debugger.h>` | no | 4 | ? | unknown |  |
| `<mgba/internal/arm/decoder-inlines.h>` | no | 4 | ? | unknown |  |
| `<mgba/internal/debugger/gdb-stub.h>` | no | 4 | ? | unknown |  |
| `<mgba/internal/debugger/parser.h>` | no | 4 | ? | unknown |  |
| `<mgba/internal/gba/audio.h>` | no | 4 | ? | unknown |  |
| `<mgba/internal/gba/cheats.h>` | no | 4 | ? | unknown |  |
| `<mgba/internal/gba/renderers/cache-set.h>` | no | 4 | ? | unknown |  |
| `<mgba/internal/gba/video.h>` | no | 4 | ? | unknown |  |
| `<mgba/script/base.h>` | no | 4 | ? | unknown |  |
| `<sys/time.h>` | no | 4 | ? | unknown |  |
| `<GLES3/gl3.h>` | no | 3 | ? | unknown |  |
| `<QAbstractListModel>` | no | 3 | ? | unknown |  |
| `<QColor>` | no | 3 | ? | unknown |  |
| `<QElapsedTimer>` | no | 3 | ? | unknown |  |
| `<QFont>` | no | 3 | ? | unknown |  |
| `<QQueue>` | no | 3 | ? | unknown |  |
| `<QSize>` | no | 3 | ? | unknown |  |
| `<SDL.h>` | no | 3 | ? | unknown |  |
| `<config.h>` | no | 3 | ? | unknown |  |
| `<intrin.h>` | no | 3 | ? | unknown |  |
| `<mgba-util/geometry.h>` | no | 3 | ? | unknown |  |
| `<mgba-util/md5.h>` | no | 3 | ? | unknown |  |
| `<mgba-util/patch/ips.h>` | no | 3 | ? | unknown |  |
| `<mgba-util/platform/psp2/sce-vfs.h>` | no | 3 | ? | unknown |  |
| `<mgba-util/sha1.h>` | no | 3 | ? | unknown |  |
| `<mgba/core/map-cache.h>` | no | 3 | ? | unknown |  |
| `<mgba/core/mem-search.h>` | no | 3 | ? | unknown |  |
| `<mgba/feature/video-logger.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/debugger/access-logger.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/debugger/stack-trace.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/gb/memory.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/gb/overrides.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/gb/renderers/cache-set.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/gba/bios.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/gba/overrides.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/gba/savedata.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/gba/sio.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/script/types.h>` | no | 3 | ? | unknown |  |
| `<mgba/internal/sm83/debugger/debugger.h>` | no | 3 | ? | unknown |  |
| `<mgba/script.h>` | no | 3 | ? | unknown |  |
| `<mgba/script/console.h>` | no | 3 | ? | unknown |  |
| `<mgba/script/input.h>` | no | 3 | ? | unknown |  |
| `<mgba/script/types.h>` | no | 3 | ? | unknown |  |
| `<process.h>` | no | 3 | ? | unknown |  |
| `<psp2/io/stat.h>` | no | 3 | ? | unknown |  |
| `<psp2/kernel/threadmgr.h>` | no | 3 | ? | unknown |  |
| `<switch.h>` | no | 3 | ? | unknown |  |
| `<sys/auxv.h>` | no | 3 | ? | unknown |  |
| `<utime.h>` | no | 3 | ? | unknown |  |
| `<vita2d.h>` | no | 3 | ? | unknown |  |
| `<3ds/gpu/gx.h>` | no | 2 | ? | unknown |  |
| `<PNG_ZLIB_HEADER>` | no | 2 | ? | unknown |  |
| `<QDateTime>` | no | 2 | ? | unknown |  |
| `<QLineEdit>` | no | 2 | ? | unknown |  |
| `<QPointer>` | no | 2 | ? | unknown |  |
| `<QReadWriteLock>` | no | 2 | ? | unknown |  |
| `<QStaticText>` | no | 2 | ? | unknown |  |
| `<QVariant>` | no | 2 | ? | unknown |  |
| `<QWaitCondition>` | no | 2 | ? | unknown |  |
| `<algorithm>` | no | 2 | ? | unknown |  |
| `<alloc.h>` | no | 2 | ? | unknown |  |
| `<arm64_neon.h>` | no | 2 | ? | unknown |  |
| `<arm_neon.h>` | no | 2 | ? | unknown |  |
| `<elf.h>` | no | 2 | ? | unknown |  |
| `<epoxy/gl.h>` | no | 2 | ? | unknown |  |
| `<fenv.h>` | no | 2 | ? | unknown |  |
| `<malloc/malloc.h>` | no | 2 | ? | unknown |  |
| `<mgba-util/convolve.h>` | no | 2 | ? | unknown |  |
| `<mgba-util/patch/fast.h>` | no | 2 | ? | unknown |  |
| `<mgba-util/ring-fifo.h>` | no | 2 | ? | unknown |  |
| `<mgba-util/text-codec.h>` | no | 2 | ? | unknown |  |
| `<mgba/core/library.h>` | no | 2 | ? | unknown |  |
| `<mgba/core/lockstep.h>` | no | 2 | ? | unknown |  |
| `<mgba/feature/proxy-backend.h>` | no | 2 | ? | unknown |  |
| `<mgba/feature/thread-proxy.h>` | no | 2 | ? | unknown |  |
| `<mgba/feature/updater.h>` | no | 2 | ? | unknown |  |
| `<mgba/flags.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/arm/debugger/cli-debugger.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/arm/emitter-arm.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/arm/emitter-thumb.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/arm/isa-arm.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/arm/isa-thumb.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/debugger/cli-el-backend.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/cheats.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/debugger/cli.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/debugger/debugger.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/debugger/symbols.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/input.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/renderers/proxy.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/renderers/software.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/sio.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/sio/lockstep.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/sio/printer.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gb/timer.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gba/cart/ereader.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gba/cart/gpio.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gba/debugger/cli.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gba/renderers/gl.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gba/renderers/proxy.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gba/renderers/video-software.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gba/sio/dolphin.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/gba/sio/lockstep.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/script/lua.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/script/socket.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/sm83/debugger/cli-debugger.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/sm83/decoder.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/sm83/emitter-sm83.h>` | no | 2 | ? | unknown |  |
| `<mgba/internal/sm83/isa-sm83.h>` | no | 2 | ? | unknown |  |
| `<mgba/script/canvas.h>` | no | 2 | ? | unknown |  |
| `<mgba/script/storage.h>` | no | 2 | ? | unknown |  |
| `<psp2/appmgr.h>` | no | 2 | ? | unknown |  |
| `<psp2/ctrl.h>` | no | 2 | ? | unknown |  |
| `<psp2/display.h>` | no | 2 | ? | unknown |  |
| `<psp2/kernel/processmgr.h>` | no | 2 | ? | unknown |  |
| `<psp2/kernel/sysmem.h>` | no | 2 | ? | unknown |  |
| `<psp2/touch.h>` | no | 2 | ? | unknown |  |
| `<shlwapi.h>` | no | 2 | ? | unknown |  |
| `<strsafe.h>` | no | 2 | ? | unknown |  |
| `<sys/ioctl.h>` | no | 2 | ? | unknown |  |
| `<sys/iosupport.h>` | no | 2 | ? | unknown |  |
| `<3ds/archive.h>` | no | 1 | ? | unknown |  |
| `<3ds/gpu/gpu.h>` | no | 1 | ? | unknown |  |
| `<3ds/thread.h>` | no | 1 | ? | unknown |  |
| `<CoreFoundation/CFBundle.h>` | no | 1 | ? | unknown |  |
| `<CoreFoundation/CFString.h>` | no | 1 | ? | unknown |  |
| `<CoreFoundation/CFURL.h>` | no | 1 | ? | unknown |  |
| `<EGL/egl.h>` | no | 1 | ? | unknown |  |
| `<FT_FREETYPE_H>` | no | 1 | ? | unknown |  |
| `<FT_MODULE_H>` | no | 1 | ? | unknown |  |
| `<FT_STROKER_H>` | no | 1 | ? | unknown |  |
| `<FindDirectory.h>` | no | 1 | ? | unknown |  |
| `<GL/gl.h>` | no | 1 | ? | unknown |  |
| `<GL/glext.h>` | no | 1 | ? | unknown |  |
| `<GLES2/gl2.h>` | no | 1 | ? | unknown |  |
| `<GLES3/gl31.h>` | no | 1 | ? | unknown |  |
| `<INC_STRINGIFY(SQLITE_CUSTOM_INCLUDE)>` | no | 1 | ? | unknown |  |
| `<OS.h>` | no | 1 | ? | unknown |  |
| `<OpenGL/gl.h>` | no | 1 | ? | unknown |  |
| `<OpenGL/gl3.h>` | no | 1 | ? | unknown |  |
| `<PNG_ARM_NEON_FILE>` | no | 1 | ? | unknown |  |
| `<PNG_MIPS_MMI_FILE>` | no | 1 | ? | unknown |  |
| `<PNG_MIPS_MSA_FILE>` | no | 1 | ? | unknown |  |
| `<PNG_POWERPC_VSX_FILE>` | no | 1 | ? | unknown |  |
| `<QAbstractButton>` | no | 1 | ? | unknown |  |
| `<QAbstractScrollArea>` | no | 1 | ? | unknown |  |
| `<QAbstractVideoSurface>` | no | 1 | ? | unknown |  |
| `<QAction>` | no | 1 | ? | unknown |  |
| `<QApplication>` | no | 1 | ? | unknown |  |
| `<QAtomicInt>` | no | 1 | ? | unknown |  |
| `<QAtomicInteger>` | no | 1 | ? | unknown |  |
| `<QAudioFormat>` | no | 1 | ? | unknown |  |
| `<QAudioOutput>` | no | 1 | ? | unknown |  |
| `<QAudioSink>` | no | 1 | ? | unknown |  |
| `<QBitmap>` | no | 1 | ? | unknown |  |
| `<QCamera>` | no | 1 | ? | unknown |  |
| `<QDataStream>` | no | 1 | ? | unknown |  |
| `<QEvent>` | no | 1 | ? | unknown |  |
| `<QFileDevice>` | no | 1 | ? | unknown |  |
| `<QFileDialog>` | no | 1 | ? | unknown |  |
| `<QFileInfo>` | no | 1 | ? | unknown |  |
| `<QGroupBox>` | no | 1 | ? | unknown |  |
| `<QHeaderView>` | no | 1 | ? | unknown |  |
| `<QHostAddress>` | no | 1 | ? | unknown |  |
| `<QIODevice>` | no | 1 | ? | unknown |  |
| `<QIcon>` | no | 1 | ? | unknown |  |
| `<QKeySequence>` | no | 1 | ? | unknown |  |
| `<QLabel>` | no | 1 | ? | unknown |  |
| `<QListWidget>` | no | 1 | ? | unknown |  |
| `<QLoggingCategory>` | no | 1 | ? | unknown |  |
| `<QMainWindow>` | no | 1 | ? | unknown |  |
| `<QMediaCaptureSession>` | no | 1 | ? | unknown |  |
| `<QMenu>` | no | 1 | ? | unknown |  |
| `<QMouseEvent>` | no | 1 | ? | unknown |  |
| `<QMultiMap>` | no | 1 | ? | unknown |  |
| `<QNetworkAccessManager>` | no | 1 | ? | unknown |  |
| `<QNetworkReply>` | no | 1 | ? | unknown |  |
| `<QOffscreenSurface>` | no | 1 | ? | unknown |  |
| `<QOpenGLContext>` | no | 1 | ? | unknown |  |
| `<QOpenGLShaderProgram>` | no | 1 | ? | unknown |  |
| `<QOpenGLVertexArrayObject>` | no | 1 | ? | unknown |  |
| `<QOpenGLWidget>` | no | 1 | ? | unknown |  |
| `<QPainter>` | no | 1 | ? | unknown |  |
| `<QPair>` | no | 1 | ? | unknown |  |
| `<QPicture>` | no | 1 | ? | unknown |  |
| `<QPlainTextEdit>` | no | 1 | ? | unknown |  |
| `<QProcess>` | no | 1 | ? | unknown |  |
| `<QRect>` | no | 1 | ? | unknown |  |
| `<QRunnable>` | no | 1 | ? | unknown |  |
| `<QSettings>` | no | 1 | ? | unknown |  |
| `<QStackedWidget>` | no | 1 | ? | unknown |  |
| `<QStringListModel>` | no | 1 | ? | unknown |  |
| `<QStyledItemDelegate>` | no | 1 | ? | unknown |  |
| `<QTextCursor>` | no | 1 | ? | unknown |  |
| `<QTextDocument>` | no | 1 | ? | unknown |  |
| `<QTextStream>` | no | 1 | ? | unknown |  |
| `<QThread>` | no | 1 | ? | unknown |  |
| `<QThreadPool>` | no | 1 | ? | unknown |  |
| `<QTransform>` | no | 1 | ? | unknown |  |
| `<QTreeView>` | no | 1 | ? | unknown |  |
| `<QUrl>` | no | 1 | ? | unknown |  |
| `<QValidator>` | no | 1 | ? | unknown |  |
| `<QVideoFrame>` | no | 1 | ? | unknown |  |
| `<QVideoFrameFormat>` | no | 1 | ? | unknown |  |
| `<QVideoSink>` | no | 1 | ? | unknown |  |
| `<QVideoSurfaceFormat>` | no | 1 | ? | unknown |  |
| `<QtDebug>` | no | 1 | ? | unknown |  |
| `<TargetConditionals.h>` | no | 1 | ? | unknown |  |
| `<Windows.h>` | no | 1 | ? | unknown |  |
| `<X11/Xlib.h>` | no | 1 | ? | unknown |  |
| `<X11/Xos.h>` | no | 1 | ? | unknown |  |
| `<X11/Xutil.h>` | no | 1 | ? | unknown |  |
| `<X11/keysym.h>` | no | 1 | ? | unknown |  |
| `<altivec.h>` | no | 1 | ? | unknown |  |
| `<asm/hwcap.h>` | no | 1 | ? | unknown |  |
| `<atomic>` | no | 1 | ? | unknown |  |
| `<cassert>` | no | 1 | ? | unknown |  |
| `<cexcept.h>` | no | 1 | ? | unknown |  |
| `<citro3d.h>` | no | 1 | ? | unknown |  |
| `<cmath>` | no | 1 | ? | unknown |  |
| `<cmnintrin.h>` | no | 1 | ? | unknown |  |
| `<commdlg.h>` | no | 1 | ? | unknown |  |
| `<conio.h>` | no | 1 | ? | unknown |  |
| `<cpu-features.h>` | no | 1 | ? | unknown |  |
| `<crtdbg.h>` | no | 1 | ? | unknown |  |
| `<crtdefs.h>` | no | 1 | ? | unknown |  |
| `<cstdio>` | no | 1 | ? | unknown |  |
| `<cstdlib>` | no | 1 | ? | unknown |  |
| `<cstring>` | no | 1 | ? | unknown |  |
| `<emmintrin.h>` | no | 1 | ? | unknown |  |
| `<endian.h>` | no | 1 | ? | unknown |  |
| `<fat.h>` | no | 1 | ? | unknown |  |
| `<fstream.h>` | no | 1 | ? | unknown |  |
| `<ft2build.h>` | no | 1 | ? | unknown |  |
| `<gba_types.h>` | no | 1 | ? | unknown |  |
| `<gccore.h>` | no | 1 | ? | unknown |  |
| `<immintrin.h>` | no | 1 | ? | unknown |  |
| `<iosfwd>` | no | 1 | ? | unknown |  |
| `<istream>` | no | 1 | ? | unknown |  |
| `<iterator>` | no | 1 | ? | unknown |  |
| `<jemalloc/jemalloc.h>` | no | 1 | ? | unknown |  |
| `<json.h>` | no | 1 | ? | unknown |  |
| `<lauxlib.h>` | no | 1 | ? | unknown |  |
| `<libavresample/avresample.h>` | no | 1 | ? | unknown |  |
| `<libkern/OSAtomic.h>` | no | 1 | ? | unknown |  |
| `<limits>` | no | 1 | ? | unknown |  |
| `<lsxintrin.h>` | no | 1 | ? | unknown |  |
| `<lualib.h>` | no | 1 | ? | unknown |  |
| `<m68881.h>` | no | 1 | ? | unknown |  |
| `<malloc_np.h>` | no | 1 | ? | unknown |  |
| `<mem.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/dllexports.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/image/export.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/interpolator.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/patch/ups.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/platform/3ds/threading.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/platform/posix/threading.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/platform/psp2/threading.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/platform/switch/threading.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/platform/windows/getopt.h>` | no | 1 | ? | unknown |  |
| `<mgba-util/platform/windows/threading.h>` | no | 1 | ? | unknown |  |
| `<mgba.h>` | no | 1 | ? | unknown |  |
| `<mgba/core/bitmap-cache.h>` | no | 1 | ? | unknown |  |
| `<mgba/core/directories.h>` | no | 1 | ? | unknown |  |
| `<mgba/core/rewind.h>` | no | 1 | ? | unknown |  |
| `<mgba/internal/arm/debugger/memory-debugger.h>` | no | 1 | ? | unknown |  |
| `<mgba/internal/gb/audio.h>` | no | 1 | ? | unknown |  |
| `<mgba/internal/gba/cart/matrix.h>` | no | 1 | ? | unknown |  |
| `<mgba/internal/gba/cart/unlicensed.h>` | no | 1 | ? | unknown |  |
| `<mgba/internal/gba/renderers/common.h>` | no | 1 | ? | unknown |  |
| `<mgba/internal/gba/sharkport.h>` | no | 1 | ? | unknown |  |
| `<mgba/internal/gba/sio/gbp.h>` | no | 1 | ? | unknown |  |
| `<mgba/internal/gba/timer.h>` | no | 1 | ? | unknown |  |
| `<mgba/internal/sm83/debugger/memory-debugger.h>` | no | 1 | ? | unknown |  |
| `<minizip/unzip.h>` | no | 1 | ? | unknown |  |
| `<minizip/zip.h>` | no | 1 | ? | unknown |  |
| `<msa.h>` | no | 1 | ? | unknown |  |
| `<new>` | no | 1 | ? | unknown |  |
| `<nmmintrin.h>` | no | 1 | ? | unknown |  |
| `<ogc/machine/processor.h>` | no | 1 | ? | unknown |  |
| `<ogc/tpl.h>` | no | 1 | ? | unknown |  |
| `<ostream>` | no | 1 | ? | unknown |  |
| `<pc.h>` | no | 1 | ? | unknown |  |
| `<pixman.h>` | no | 1 | ? | unknown |  |
| `<psp2/apputil.h>` | no | 1 | ? | unknown |  |
| `<psp2/audioout.h>` | no | 1 | ? | unknown |  |
| `<psp2/camera.h>` | no | 1 | ? | unknown |  |
| `<psp2/gxm.h>` | no | 1 | ? | unknown |  |
| `<psp2/ime_dialog.h>` | no | 1 | ? | unknown |  |
| `<psp2/io/dirent.h>` | no | 1 | ? | unknown |  |
| `<psp2/motion.h>` | no | 1 | ? | unknown |  |
| `<psp2/photoexport.h>` | no | 1 | ? | unknown |  |
| `<psp2/power.h>` | no | 1 | ? | unknown |  |
| `<psp2/rtc.h>` | no | 1 | ? | unknown |  |
| `<psp2/sysmodule.h>` | no | 1 | ? | unknown |  |
| `<psp2/system_param.h>` | no | 1 | ? | unknown |  |
| `<psp2/types.h>` | no | 1 | ? | unknown |  |
| `<pthread_np.h>` | no | 1 | ? | unknown |  |
| `<random>` | no | 1 | ? | unknown |  |
| `<regex>` | no | 1 | ? | unknown |  |
| `<riscv_vector.h>` | no | 1 | ? | unknown |  |
| `<semaphore.h>` | no | 1 | ? | unknown |  |
| `<shlobj.h>` | no | 1 | ? | unknown |  |
| `<stdatomic.h>` | no | 1 | ? | unknown |  |
| `<string>` | no | 1 | ? | unknown |  |
| `<strstream.h>` | no | 1 | ? | unknown |  |
| `<switch/kernel/mutex.h>` | no | 1 | ? | unknown |  |
| `<switch/kernel/thread.h>` | no | 1 | ? | unknown |  |
| `<synchapi.h>` | no | 1 | ? | unknown |  |
| `<sys/cygwin.h>` | no | 1 | ? | unknown |  |
| `<sys/dcmd_blk.h>` | no | 1 | ? | unknown |  |
| `<sys/file.h>` | no | 1 | ? | unknown |  |
| `<sys/mount.h>` | no | 1 | ? | unknown |  |
| `<sys/param.h>` | no | 1 | ? | unknown |  |
| `<sys/statvfs.h>` | no | 1 | ? | unknown |  |
| `<sys/sysctl.h>` | no | 1 | ? | unknown |  |
| `<sys/uio.h>` | no | 1 | ? | unknown |  |
| `<termio.h>` | no | 1 | ? | unknown |  |
| `<tex3ds.h>` | no | 1 | ? | unknown |  |
| `<type_traits>` | no | 1 | ? | unknown |  |
| `<unicode/ubrk.h>` | no | 1 | ? | unknown |  |
| `<unicode/ucol.h>` | no | 1 | ? | unknown |  |
| `<unicode/uregex.h>` | no | 1 | ? | unknown |  |
| `<unicode/ustring.h>` | no | 1 | ? | unknown |  |
| `<unicode/utf16.h>` | no | 1 | ? | unknown |  |
| `<unicode/utypes.h>` | no | 1 | ? | unknown |  |
| `<unixio.h>` | no | 1 | ? | unknown |  |
| `<utility>` | no | 1 | ? | unknown |  |
| `<vecintrin.h>` | no | 1 | ? | unknown |  |
| `<vector>` | no | 1 | ? | unknown |  |
| `<vxWorks.h>` | no | 1 | ? | unknown |  |
| `<wiidrc/wiidrc.h>` | no | 1 | ? | unknown |  |
| `<wiiuse/wpad.h>` | no | 1 | ? | unknown |  |
| `<wmmintrin.h>` | no | 1 | ? | unknown |  |
| `<zconf.h>` | no | 1 | ? | unknown |  |
| `<zip.h>` | no | 1 | ? | unknown |  |
| `<libavcodec/avcodec.h>` (also `<libavcodec/bsf.h>`, `<libavcodec/version.h>`, `<libavfilter/buffersink.h>`, `<libavfilter/buffersrc.h>`, `<libavformat/avformat.h>`, `<libavutil/buffer.h>`, `<libavutil/imgutils.h>`, `<libavutil/mathematics.h>`, `<libavutil/opt.h>`, `<libavutil/version.h>`, `<libswresample/swresample.h>`, `<libswscale/swscale.h>`) | no | 2 | ffmpeg-next | partial | Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API. |
| `<dirent.h>` (also `<fcntl.h>`, `<sys/stat.h>`, `<sys/types.h>`, `<unistd.h>`) | no | 22 | std::fs, std::process, libc | good |  |
| `<zlib.h>` | no | 8 | flate2 | good |  |
| `<png.h>` | no | 4 | png, jpeg-decoder | good |  |
| `<pthread.h>` | no | 3 | std::thread | good |  |
| `<sys/mman.h>` | no | 3 | memmap2 | good |  |
| `<sqlite3.h>` | no | 2 | rusqlite | good |  |
| `<dlfcn.h>` | no | 1 | libloading | good |  |
| `<getopt.h>` | no | 1 | clap | good |  |

### Pieces, in port order

- wave 0: `include/mgba-util/` (311 lines)
- wave 0: `include/mgba-util/patch/` (38 lines)
- wave 0: `include/mgba-util/platform/3ds/` (64 lines)
- wave 0: `include/mgba-util/platform/posix/` (94 lines)
- wave 0: `include/mgba-util/platform/psp2/` (135 lines)
- wave 0: `include/mgba-util/platform/switch/` (65 lines)
- wave 0: `include/mgba/` (11 lines)
- wave 0: `include/mgba/core/` (45 lines)
- wave 0: `include/mgba/internal/` (22 lines)
- wave 0: `include/mgba/internal/sm83/` (519 lines)
- wave 0: `include/mgba/script/` (606 lines)
- wave 0: `opt/libgba/` (62 lines)
- wave 0: `src/core/bitmap-cache.c` (160 lines)
- wave 0: `src/core/cache-set.c` (71 lines)
- wave 0: `src/core/cheats.c` (761 lines)
- wave 0: `src/core/config.c` (473 lines)
- wave 0: `src/core/core.c` (498 lines)
- wave 0: `src/core/directories.c` (175 lines)
- wave 0: `src/core/input.c` (613 lines)
- wave 0: `src/core/interface.c` (133 lines)
- wave 0: `src/core/lockstep.c` (32 lines)
- wave 0: `src/core/log.c` (244 lines)
- wave 0: `src/core/map-cache.c` (193 lines)
- wave 0: `src/core/mem-search.c` (304 lines)
- wave 0: `src/core/rewind.c` (168 lines)
- wave 0: `src/core/serialize.c` (537 lines)
- wave 0: `src/core/sync.c` (107 lines)
- wave 0: `src/core/thread.c` (644 lines)
- wave 0: `src/core/tile-cache.c` (259 lines)
- wave 0: `src/core/timing.c` (125 lines)
- wave 0: `src/debugger/access-logger.c` (525 lines)
- wave 0: `src/debugger/cli-debugger-scripting.c` (113 lines)
- wave 0: `src/debugger/cli-debugger.c` (1417 lines)
- wave 0: `src/debugger/cli-el-backend.c` (211 lines)
- wave 0: `src/debugger/debugger.c` (281 lines)
- wave 0: `src/debugger/gdb-stub.c` (816 lines)
- wave 0: `src/debugger/parser.c` (860 lines)
- wave 0: `src/debugger/stack-trace.c` (116 lines)
- wave 0: `src/debugger/symbols.c` (85 lines)
- wave 0: `src/feature/commandline.c` (367 lines)
- wave 0: `src/feature/ffmpeg/` (1131 lines)
- wave 0: `src/feature/gui/` (1456 lines)
- wave 0: `src/feature/proxy-backend.c` (255 lines)
- wave 0: `src/feature/sqlite3/` (344 lines)
- wave 0: `src/feature/thread-proxy.c` (183 lines)
- wave 0: `src/feature/updater.c` (200 lines)
- wave 0: `src/feature/video-backend.c` (35 lines)
- wave 0: `src/feature/video-logger.c` (955 lines)
- wave 0: `src/gb/audio.c` (1035 lines)
- wave 0: `src/gb/cheats.c` (167 lines)
- wave 0: `src/gb/core.c` (1413 lines)
- wave 0: `src/gb/debugger/` (172 lines)
- wave 0: `src/gb/extra/` (284 lines)
- wave 0: `src/gb/input.c` (22 lines)
- wave 0: `src/gb/io.c` (697 lines)
- wave 0: `src/gb/mbc/` (1919 lines)
- wave 0: `src/gb/memory.c` (1015 lines)
- wave 0: `src/gb/overrides.c` (525 lines)
- wave 0: `src/gb/renderers/` (1214 lines)
- wave 0: `src/gb/serialize.c` (259 lines)
- wave 0: `src/gb/sio.c` (86 lines)
- wave 0: `src/gb/sio/` (465 lines)
- wave 0: `src/gb/timer.c` (127 lines)
- wave 0: `src/gb/video.c` (1104 lines)
- wave 0: `src/gba/audio.c` (484 lines)
- wave 0: `src/gba/bios.c` (930 lines)
- wave 0: `src/gba/cheats/` (1046 lines)
- wave 0: `src/gba/debugger/` (87 lines)
- wave 0: `src/gba/dma.c` (392 lines)
- wave 0: `src/gba/extra/` (508 lines)
- wave 0: `src/gba/gba.c` (957 lines)
- wave 0: `src/gba/hle-bios.c` (101 lines)
- wave 0: `src/gba/input.c` (24 lines)
- wave 0: `src/gba/io.c` (949 lines)
- wave 0: `src/gba/overrides.c` (318 lines)
- wave 0: `src/gba/renderers/` (4593 lines)
- wave 0: `src/gba/savedata.c` (720 lines)
- wave 0: `src/gba/serialize.c` (215 lines)
- wave 0: `src/gba/sharkport.c` (336 lines)
- wave 0: `src/gba/sio.c` (426 lines)
- wave 0: `src/gba/sio/` (1285 lines)
- wave 0: `src/gba/timer.c` (123 lines)
- wave 0: `src/gba/video.c` (440 lines)
- wave 0: `src/platform/` (319 lines)
- wave 0: `src/platform/3ds/3ds-vfs.c` (279 lines)
- wave 0: `src/platform/3ds/ctr-gpu.c` (180 lines)
- wave 0: `src/platform/3ds/ctru-heap.c` (18 lines)
- wave 0: `src/platform/3ds/socket.c` (2 lines)
- wave 0: `src/platform/example/client-server/` (245 lines)
- wave 0: `src/platform/libretro/` (16801 lines)
- wave 0: `src/platform/opengl/` (1431 lines)
- wave 0: `src/platform/posix/` (27 lines)
- wave 0: `src/platform/psp2/gui-font.c` (110 lines)
- wave 0: `src/platform/psp2/perf.c` (45 lines)
- wave 0: `src/platform/psp2/psp2-common.h` (7 lines)
- wave 0: `src/platform/psp2/psp2-memory.c` (23 lines)
- wave 0: `src/platform/psp2/sce-vfs.c` (309 lines)
- wave 0: `src/platform/python/lib.h` (9 lines)
- wave 0: `src/platform/python/pycommon.h` (7 lines)
- wave 0: `src/platform/qt/AboutScreen.h` (12 lines)
- wave 0: `src/platform/qt/AbstractUpdater.h` (32 lines)
- wave 0: `src/platform/qt/Action.h` (57 lines)
- wave 0: `src/platform/qt/ApplicationUpdatePrompt.h` (16 lines)
- wave 0: `src/platform/qt/ArchiveInspector.h` (14 lines)
- wave 0: `src/platform/qt/AssetInfo.h` (20 lines)
- wave 0: `src/platform/qt/AssetTile.h` (38 lines)
- wave 0: `src/platform/qt/AudioDevice.h` (35 lines)
- wave 0: `src/platform/qt/BattleChipModel.h` (40 lines)
- wave 0: `src/platform/qt/CheatsModel.h` (32 lines)
- wave 0: `src/platform/qt/CheckBoxDelegate.h` (9 lines)
- wave 0: `src/platform/qt/ColorPicker.h` (22 lines)
- wave 0: `src/platform/qt/CoreManager.h` (28 lines)
- wave 0: `src/platform/qt/DebuggerConsole.h` (17 lines)
- wave 0: `src/platform/qt/DebuggerController.h` (27 lines)
- wave 0: `src/platform/qt/DiscordCoordinator.h` (11 lines)
- wave 0: `src/platform/qt/DolphinConnector.h` (21 lines)
- wave 0: `src/platform/qt/ForwarderGenerator.h` (46 lines)
- wave 0: `src/platform/qt/GBAKeyEditor.h` (67 lines)
- wave 0: `src/platform/qt/GDBWindow.h` (28 lines)
- wave 0: `src/platform/qt/GameBoy.h` (14 lines)
- wave 0: `src/platform/qt/HistoryLineEdit.h` (27 lines)
- wave 0: `src/platform/qt/IOViewer.h` (53 lines)
- wave 0: `src/platform/qt/LoadSaveState.h` (46 lines)
- wave 0: `src/platform/qt/Log.h` (37 lines)
- wave 0: `src/platform/qt/LogView.h` (32 lines)
- wave 0: `src/platform/qt/LogWidget.h` (24 lines)
- wave 0: `src/platform/qt/MemoryDump.h` (21 lines)
- wave 0: `src/platform/qt/MemoryModel.h` (73 lines)
- wave 0: `src/platform/qt/MemorySearch.h` (26 lines)
- wave 0: `src/platform/qt/MessagePainter.h` (36 lines)
- wave 0: `src/platform/qt/MultiplayerController.h` (74 lines)
- wave 0: `src/platform/qt/OpenGLBug.h` (9 lines)
- wave 0: `src/platform/qt/Override.h` (12 lines)
- wave 0: `src/platform/qt/PlacementControl.h` (18 lines)
- wave 0: `src/platform/qt/PrinterView.h` (30 lines)
- wave 0: `src/platform/qt/ROMInfo.h` (14 lines)
- wave 0: `src/platform/qt/RegisterView.h` (25 lines)
- wave 0: `src/platform/qt/RotatedHeaderView.h` (12 lines)
- wave 0: `src/platform/qt/SavestateButton.h` (10 lines)
- wave 0: `src/platform/qt/SensorView.h` (36 lines)
- wave 0: `src/platform/qt/ShaderSelector.h` (44 lines)
- wave 0: `src/platform/qt/ShortcutModel.h` (29 lines)
- wave 0: `src/platform/qt/Swatch.h` (27 lines)
- wave 0: `src/platform/qt/TilePainter.h` (29 lines)
- wave 0: `src/platform/qt/VFileDevice.h` (35 lines)
- wave 0: `src/platform/qt/VideoDumper.h` (53 lines)
- wave 0: `src/platform/qt/VideoProxy.h` (65 lines)
- wave 0: `src/platform/qt/library/` (191 lines)
- wave 0: `src/platform/qt/scripting/` (238 lines)
- wave 0: `src/platform/qt/utils.h` (118 lines)
- wave 0: `src/platform/sdl/sdl-common.h` (20 lines)
- wave 0: `src/platform/switch/gui-font.c` (405 lines)
- wave 0: `src/platform/wii/gui-font.c` (200 lines)
- wave 0: `src/platform/windows/` (172 lines)
- wave 0: `src/script/canvas.c` (253 lines)
- wave 0: `src/script/console.c` (121 lines)
- wave 0: `src/script/context.c` (430 lines)
- wave 0: `src/script/engines/` (1496 lines)
- wave 0: `src/script/image.c` (403 lines)
- wave 0: `src/script/socket.c` (257 lines)
- wave 0: `src/script/stdlib.c` (274 lines)
- wave 0: `src/script/storage.c` (491 lines)
- wave 0: `src/script/test.h` (20 lines)
- wave 0: `src/script/types.c` (1729 lines)
- wave 0: `src/sm83/debugger/` (425 lines)
- wave 0: `src/sm83/decoder.c` (520 lines)
- wave 0: `src/sm83/isa-sm83.c` (679 lines)
- wave 0: `src/sm83/sm83.c` (173 lines)
- wave 0: `src/third-party/discord-rpc/include/` (90 lines)
- wave 0: `src/third-party/discord-rpc/include/rapidjson/msinttypes/` (405 lines)
- wave 0: `src/third-party/discord-rpc/src/backoff.h` (34 lines)
- wave 0: `src/third-party/discord-rpc/src/connection.h` (13 lines)
- wave 0: `src/third-party/discord-rpc/src/msg_queue.h` (27 lines)
- wave 0: `src/third-party/discord-rpc/src/serialization.h` (180 lines)
- wave 0: `src/third-party/inih/` (220 lines)
- wave 0: `src/third-party/libpng/contrib/arm-neon/` (165 lines)
- wave 0: `src/third-party/libpng/contrib/gregbook/` (4553 lines)
- wave 0: `src/third-party/libpng/contrib/mips-msa/` (30 lines)
- wave 0: `src/third-party/libpng/contrib/oss-fuzz/` (271 lines)
- wave 0: `src/third-party/libpng/contrib/pngminim/decoder/` (4 lines)
- wave 0: `src/third-party/libpng/contrib/pngminim/encoder/` (4 lines)
- wave 0: `src/third-party/libpng/contrib/pngminim/preader/` (4 lines)
- wave 0: `src/third-party/libpng/contrib/pngminus/png2pnm.c` (285 lines)
- wave 0: `src/third-party/libpng/contrib/pngminus/pnm2png.c` (489 lines)
- wave 0: `src/third-party/libpng/contrib/powerpc-vsx/` (44 lines)
- wave 0: `src/third-party/libpng/contrib/visupng/` (971 lines)
- wave 0: `src/third-party/libpng/example.c` (399 lines)
- wave 0: `src/third-party/libpng/pngconf.h` (304 lines)
- wave 0: `src/third-party/libpng/pngdebug.h` (115 lines)
- wave 0: `src/third-party/libpng/pnginfo.h` (125 lines)
- wave 0: `src/third-party/libpng/pngstruct.h` (305 lines)
- wave 0: `src/third-party/lzma/Util/LzmaLib/` (9 lines)
- wave 0: `src/third-party/zlib/contrib/blast/blast.c` (235 lines)
- wave 0: `src/third-party/zlib/contrib/crc32vx/crc32_vx_hooks.h` (4 lines)
- wave 0: `src/third-party/zlib/contrib/infback9/inffix9.h` (97 lines)
- wave 0: `src/third-party/zlib/contrib/infback9/inflate9.h` (19 lines)
- wave 0: `src/third-party/zlib/contrib/infback9/inftree9.c` (180 lines)
- wave 0: `src/third-party/zlib/contrib/iostream/` (87 lines)
- wave 0: `src/third-party/zlib/contrib/iostream2/` (174 lines)
- wave 0: `src/third-party/zlib/contrib/iostream3/zfstream.h` (141 lines)
- wave 0: `src/third-party/zlib/contrib/minizip/crypt.h` (68 lines)
- wave 0: `src/third-party/zlib/contrib/minizip/ints.h` (50 lines)
- wave 0: `src/third-party/zlib/contrib/puff/bin-writer.c` (17 lines)
- wave 0: `src/third-party/zlib/contrib/puff/puff.c` (352 lines)
- wave 0: `src/third-party/zlib/contrib/testzlib/testzlib.c` (231 lines)
- wave 0: `src/third-party/zlib/inffixed.h` (84 lines)
- wave 0: `src/third-party/zlib/zconf.h` (445 lines)
- wave 0: `src/tools/` (1028 lines)
- wave 0: `src/util/audio-buffer.c` (43 lines)
- wave 0: `src/util/audio-resampler.c` (91 lines)
- wave 0: `src/util/circle-buffer.c` (259 lines)
- wave 0: `src/util/convolve.c` (170 lines)
- wave 0: `src/util/crc32.c` (87 lines)
- wave 0: `src/util/elf-read.c` (106 lines)
- wave 0: `src/util/formatting.c` (76 lines)
- wave 0: `src/util/gbk-table.c` (129 lines)
- wave 0: `src/util/geometry.c` (79 lines)
- wave 0: `src/util/gui.c` (70 lines)
- wave 0: `src/util/gui/` (923 lines)
- wave 0: `src/util/hash.c` (68 lines)
- wave 0: `src/util/image.c` (982 lines)
- wave 0: `src/util/image/` (1005 lines)
- wave 0: `src/util/interpolator.c` (92 lines)
- wave 0: `src/util/md5.c` (150 lines)
- wave 0: `src/util/memory.c` (8 lines)
- wave 0: `src/util/patch-fast.c` (117 lines)
- wave 0: `src/util/patch-ips.c` (73 lines)
- wave 0: `src/util/patch-ups.c` (243 lines)
- wave 0: `src/util/patch.c` (15 lines)
- wave 0: `src/util/ring-fifo.c` (81 lines)
- wave 0: `src/util/sfo.c` (178 lines)
- wave 0: `src/util/sha1.c` (204 lines)
- wave 0: `src/util/string.c` (654 lines)
- wave 0: `src/util/table.c` (612 lines)
- wave 0: `src/util/text-codec.c` (179 lines)
- wave 0: `src/util/vector.c` (12 lines)
- wave 0: `src/util/vfs.c` (326 lines)
- wave 1: `src/core/library.c` (516 lines)
- wave 1: `src/gb/mbc.c` (644 lines)
- wave 1: `src/gba/cart/` (2624 lines)
- wave 1: `src/gba/cheats.c` (347 lines)
- wave 1: `src/gba/memory.c` (1803 lines)
- wave 1: `src/platform/3ds/gui-font.c` (149 lines)
- wave 1: `src/platform/3ds/main.c` (969 lines)
- wave 1: `src/platform/python/core.c` (12 lines)
- wave 1: `src/platform/python/engine.c` (87 lines)
- wave 1: `src/platform/python/log.c` (14 lines)
- wave 1: `src/platform/python/vfs-py.c` (22 lines)
- wave 1: `src/platform/qt/ActionMapper.h` (64 lines)
- wave 1: `src/platform/qt/ApplicationUpdater.h` (45 lines)
- wave 1: `src/platform/qt/BattleChipUpdater.h` (12 lines)
- wave 1: `src/platform/qt/BattleChipView.h` (38 lines)
- wave 1: `src/platform/qt/CheatsView.h` (29 lines)
- wave 1: `src/platform/qt/ConfigController.h` (101 lines)
- wave 1: `src/platform/qt/CoreController.h` (267 lines)
- wave 1: `src/platform/qt/DebuggerConsoleController.h` (46 lines)
- wave 1: `src/platform/qt/Display.h` (86 lines)
- wave 1: `src/platform/qt/ForwarderController.h` (53 lines)
- wave 1: `src/platform/qt/ForwarderGenerator3DS.h` (35 lines)
- wave 1: `src/platform/qt/ForwarderGeneratorVita.h` (20 lines)
- wave 1: `src/platform/qt/FrameView.h` (91 lines)
- wave 1: `src/platform/qt/GBAOverride.h` (13 lines)
- wave 1: `src/platform/qt/GBOverride.h` (12 lines)
- wave 1: `src/platform/qt/GDBController.h` (29 lines)
- wave 1: `src/platform/qt/GIFView.h` (32 lines)
- wave 1: `src/platform/qt/MapView.h` (36 lines)
- wave 1: `src/platform/qt/ObjView.h` (36 lines)
- wave 1: `src/platform/qt/OverrideView.h` (39 lines)
- wave 1: `src/platform/qt/PaletteView.h` (22 lines)
- wave 1: `src/platform/qt/TileView.h` (29 lines)
- wave 1: `src/platform/sdl/sdl-audio.c` (165 lines)
- wave 1: `src/platform/sdl/sdl-events.c` (1142 lines)
- wave 1: `src/platform/switch/main.c` (984 lines)
- wave 1: `src/third-party/lzma/Util/7z/` (561 lines)
- wave 1: `src/third-party/lzma/Util/Lzma/` (207 lines)
- wave 1: `src/third-party/lzma/Util/SfxSetup/` (570 lines)
- wave 1: `src/third-party/zlib/contrib/blast/blast-test.c` (28 lines)
- wave 1: `src/third-party/zlib/contrib/infback9/infback9.c` (477 lines)
- wave 1: `src/third-party/zlib/contrib/minizip/ioapi.c` (190 lines)
- wave 1: `src/third-party/zlib/contrib/minizip/skipset.h` (224 lines)
- wave 1: `src/third-party/zlib/contrib/puff/pufftest.c` (125 lines)
- wave 1: `src/third-party/zlib/zlib.h` (335 lines)
- wave 1: `src/util/configuration.c` (198 lines)
- wave 1: `src/util/vfs/` (2003 lines)
- wave 2: `src/platform/psp2/main.c` (271 lines)
- wave 2: `src/platform/python/_builder.h` (62 lines)
- wave 2: `src/platform/qt/AudioProcessor.h` (38 lines)
- wave 2: `src/platform/qt/DisplayGL.h` (204 lines)
- wave 2: `src/platform/qt/DisplayQt.h` (62 lines)
- wave 2: `src/platform/qt/ForwarderView.h` (30 lines)
- wave 2: `src/platform/qt/GBAApp.h` (98 lines)
- wave 2: `src/platform/qt/MemoryAccessLogController.h` (60 lines)
- wave 2: `src/platform/qt/MemoryAccessLogView.h` (30 lines)
- wave 2: `src/platform/qt/ReportView.h` (49 lines)
- wave 2: `src/platform/qt/SaveConverter.h` (82 lines)
- wave 2: `src/platform/qt/VideoView.h` (93 lines)
- wave 2: `src/platform/qt/input/` (293 lines)
- wave 2: `src/platform/sdl/gl-common.c`, `src/platform/sdl/main.c`, tangled: one piece (418 lines)
- wave 2: `src/third-party/libpng/intel/` (261 lines)
- wave 2: `src/third-party/libpng/pngerror.c` (550 lines)
- wave 2: `src/third-party/libpng/pngget.c` (1106 lines)
- wave 2: `src/third-party/libpng/pngmem.c` (165 lines)
- wave 2: `src/third-party/libpng/pngpread.c` (675 lines)
- wave 2: `src/third-party/libpng/pngread.c` (2621 lines)
- wave 2: `src/third-party/libpng/pngrio.c` (52 lines)
- wave 2: `src/third-party/libpng/pngrtran.c` (3688 lines)
- wave 2: `src/third-party/libpng/pngset.c` (1432 lines)
- wave 2: `src/third-party/libpng/pngtest.c` (1634 lines)
- wave 2: `src/third-party/libpng/pngtrans.c` (669 lines)
- wave 2: `src/third-party/libpng/pngwio.c` (80 lines)
- wave 2: `src/third-party/libpng/pngwrite.c` (1672 lines)
- wave 2: `src/third-party/libpng/pngwtran.c` (429 lines)
- wave 2: `src/third-party/libpng/pngwutil.c` (1888 lines)
- wave 2: `src/third-party/libpng/scripts/` (42 lines)
- wave 2: `src/third-party/zlib/compress.c` (64 lines)
- wave 2: `src/third-party/zlib/contrib/minizip/iowin32.c` (370 lines)
- wave 2: `src/third-party/zlib/contrib/minizip/zip.c` (1646 lines)
- wave 2: `src/third-party/zlib/gzguts.h` (154 lines)
- wave 2: `src/third-party/zlib/uncompr.c` (64 lines)
- wave 3: `src/platform/qt/AudioProcessorDummy.h` (28 lines)
- wave 3: `src/platform/qt/AudioProcessorQt.h` (35 lines)
- wave 3: `src/platform/qt/AudioProcessorSDL.h` (24 lines)
- wave 3: `src/platform/qt/InputController.h` (159 lines)
- wave 3: `src/platform/qt/InputProfile.h` (76 lines)
- wave 3: `src/platform/qt/KeyEditor.h` (47 lines)
- wave 3: `src/platform/qt/LogController.h` (60 lines)
- wave 3: `src/platform/qt/MemoryAccessLogModel.h` (37 lines)
- wave 3: `src/platform/qt/ShortcutController.h` (98 lines)
- wave 3: `src/platform/qt/ShortcutView.h` (31 lines)
- wave 3: `src/platform/sdl/gl-sdl.c` (46 lines)
- wave 3: `src/platform/sdl/gles2-sdl.c` (53 lines)
- wave 3: `src/platform/sdl/sw-sdl1.c` (90 lines)
- wave 3: `src/platform/sdl/sw-sdl2.c` (62 lines)
- wave 3: `src/third-party/zlib/contrib/minizip/miniunz.c` (539 lines)
- wave 3: `src/third-party/zlib/contrib/minizip/minizip.c` (408 lines)
- wave 3: `src/third-party/zlib/contrib/minizip/mztools.c` (245 lines)
- wave 3: `src/third-party/zlib/gzclose.c` (12 lines)
- wave 3: `src/third-party/zlib/gzlib.c` (450 lines)
- wave 3: `src/third-party/zlib/gzread.c` (434 lines)
- wave 3: `src/third-party/zlib/gzwrite.c` (484 lines)
- wave 3: `src/third-party/zlib/zutil.c` (228 lines)
- wave 4: `src/platform/qt/LogConfigModel.h` (36 lines)
- wave 4: `src/platform/qt/MemoryView.h` (42 lines)
- wave 4: `src/third-party/zlib/adler32.c` (122 lines)
- wave 4: `src/third-party/zlib/contrib/crc32vx/crc32_vx.c` (104 lines)
- wave 4: `src/third-party/zlib/inffast.c`, `src/third-party/zlib/inflate.c`, `src/third-party/zlib/inftrees.c`, tangled: one piece (1585 lines)
- wave 5: `src/platform/qt/SettingsView.h` (91 lines)
- wave 5: `src/third-party/zlib/infback.c` (452 lines)
- wave 6: `src/platform/qt/Window.h` (239 lines)

### Decisions for the user

**D1** (shape): The app is a cli, entered through src/platform/3ds/main.c, src/platform/example/client-server/client.c, src/platform/example/client-server/server.c, src/platform/headless-main.c, src/platform/psp2/main.c, src/platform/psp2/perf.c, src/platform/sdl/main.c, src/platform/switch/main.c, src/platform/wii/main.c, src/third-party/libpng/contrib/gregbook/rpng-x.c, src/third-party/libpng/contrib/gregbook/rpng2-x.c, src/third-party/libpng/contrib/gregbook/wpng.c, src/third-party/libpng/contrib/libtests/fakepng.c, src/third-party/libpng/contrib/libtests/makepng.c, src/third-party/libpng/contrib/libtests/pnggetset.c, src/third-party/libpng/contrib/libtests/pngimage.c, src/third-party/libpng/contrib/libtests/pngstest.c, src/third-party/libpng/contrib/libtests/pngunknown.c, src/third-party/libpng/contrib/libtests/pngvalid.c, src/third-party/libpng/contrib/libtests/readpng.c, src/third-party/libpng/contrib/libtests/tarith.c, src/third-party/libpng/contrib/libtests/timepng.c, src/third-party/libpng/contrib/pngminus/png2pnm.c, src/third-party/libpng/contrib/pngminus/pnm2png.c, src/third-party/libpng/contrib/tools/checksum-icc.c, src/third-party/libpng/contrib/tools/cvtcolor.c, src/third-party/libpng/contrib/tools/genpng.c, src/third-party/libpng/contrib/tools/makesRGB.c, src/third-party/libpng/contrib/tools/png-fix-itxt.c, src/third-party/libpng/contrib/tools/pngcp.c, src/third-party/libpng/contrib/tools/pngfix.c, src/third-party/libpng/example.c, src/third-party/libpng/pngtest.c, src/third-party/zlib/contrib/blast/blast-test.c, src/third-party/zlib/contrib/minizip/miniunz.c, src/third-party/zlib/contrib/minizip/minizip.c, src/third-party/zlib/contrib/puff/bin-writer.c, src/third-party/zlib/contrib/puff/pufftest.c, src/third-party/zlib/contrib/testzlib/testzlib.c, src/third-party/zlib/crc32.c, src/third-party/zlib/inftrees.c, src/tools/docgen.c, src/tools/font-sdf.c, src/tools/updater-main.c. Port every entry point, in that shape?

> Yes: a clap front door (`app front-door`) takes every command over first

**D2** (error text): `app replay` compares the original's error messages (standard error) byte for byte. Is their exact wording part of the contract (scripts or users match on it)?

> Keep it exact (the default) when anything reads the messages; otherwise record with `--stderr status-only`, so a case that fails with the original's exit code or status passes on other wording

**D3** (keep include/mgba-util/platform/windows/): include/mgba-util/platform/windows/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D4** (keep include/mgba/internal/arm/): include/mgba/internal/arm/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D5** (keep src/arm/arm.c): src/arm/arm.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D6** (keep src/arm/debugger/): src/arm/debugger/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D7** (keep src/arm/decoder-arm.c): src/arm/decoder-arm.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D8** (keep src/arm/decoder-thumb.c): src/arm/decoder-thumb.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D9** (keep src/arm/decoder.c): src/arm/decoder.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D10** (keep src/arm/isa-arm.c): src/arm/isa-arm.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D11** (keep src/arm/isa-thumb.c): src/arm/isa-thumb.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D12** (keep src/core/scripting.c): src/core/scripting.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D13** (keep src/gb/gb.c): src/gb/gb.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D14** (keep src/gba/core.c): src/gba/core.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D15** (keep src/platform/psp2/psp2-context.c): src/platform/psp2/psp2-context.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D16** (keep src/platform/qt/AssetView.h): src/platform/qt/AssetView.h stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D17** (keep src/platform/wii/main.c): src/platform/wii/main.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D18** (keep src/script/input.c): src/script/input.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D19** (keep src/third-party/discord-rpc/include/rapidjson/): src/third-party/discord-rpc/include/rapidjson/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D20** (keep src/third-party/discord-rpc/src/rpc_connection.h): src/third-party/discord-rpc/src/rpc_connection.h stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D21** (keep src/third-party/libpng/arm/): src/third-party/libpng/arm/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D22** (keep src/third-party/libpng/contrib/libtests/): src/third-party/libpng/contrib/libtests/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D23** (keep src/third-party/libpng/contrib/mips-mmi/): src/third-party/libpng/contrib/mips-mmi/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D24** (keep src/third-party/libpng/contrib/tools/): src/third-party/libpng/contrib/tools/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D25** (keep src/third-party/libpng/loongarch/): src/third-party/libpng/loongarch/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D26** (keep src/third-party/libpng/mips/): src/third-party/libpng/mips/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D27** (keep src/third-party/libpng/png.c): src/third-party/libpng/png.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D28** (keep src/third-party/libpng/pngrutil.c): src/third-party/libpng/pngrutil.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D29** (keep src/third-party/libpng/powerpc/): src/third-party/libpng/powerpc/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D30** (keep src/third-party/libpng/riscv/): src/third-party/libpng/riscv/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D31** (keep src/third-party/lzma/): src/third-party/lzma/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D32** (keep src/third-party/sqlite3/): src/third-party/sqlite3/ stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D33** (keep src/third-party/zlib/contrib/minizip/unzip.c): src/third-party/zlib/contrib/minizip/unzip.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D34** (keep src/third-party/zlib/crc32.c): src/third-party/zlib/crc32.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D35** (keep src/third-party/zlib/deflate.c): src/third-party/zlib/deflate.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D36** (keep src/third-party/zlib/trees.c): src/third-party/zlib/trees.c stays in the source language (Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target). What replaces it in the Rust app, or does it stay outside?

> Keep it outside the Rust app, behind the front door, and decide its replacement once the rest is Rust

**D37** (dependency <mgba-util/vfs.h>): Which crate replaces <mgba-util/vfs.h> (used by 66 units)?

> Research it against primary sources into rust/research/<mgba-util-vfs.h>.md before porting what uses it

**D38** (dependency <mgba/core/core.h>): Which crate replaces <mgba/core/core.h> (used by 52 units)?

> Research it against primary sources into rust/research/<mgba-core-core.h>.md before porting what uses it

**D39** (dependency <memory>): Which crate replaces <memory> (used by 42 units)?

> Research it against primary sources into rust/research/<memory>.md before porting what uses it

**D40** (dependency <mgba-util/string.h>): Which crate replaces <mgba-util/string.h> (used by 39 units)?

> Research it against primary sources into rust/research/<mgba-util-string.h>.md before porting what uses it

**D41** (dependency <mgba-util/memory.h>): Which crate replaces <mgba-util/memory.h> (used by 34 units)?

> Research it against primary sources into rust/research/<mgba-util-memory.h>.md before porting what uses it

**D42** (dependency <mgba/internal/gba/gba.h>): Which crate replaces <mgba/internal/gba/gba.h> (used by 30 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-gba.h>.md before porting what uses it

**D43** (dependency <mgba-util/common.h>): Which crate replaces <mgba-util/common.h> (used by 26 units)?

> Research it against primary sources into rust/research/<mgba-util-common.h>.md before porting what uses it

**D44** (dependency <mgba/internal/gb/gb.h>): Which crate replaces <mgba/internal/gb/gb.h> (used by 22 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-gb.h>.md before porting what uses it

**D45** (dependency <QObject>): Which crate replaces <QObject> (used by 20 units)?

> Research it against primary sources into rust/research/<QObject>.md before porting what uses it

**D46** (dependency <QTimer>): Which crate replaces <QTimer> (used by 18 units)?

> Research it against primary sources into rust/research/<QTimer>.md before porting what uses it

**D47** (dependency <mgba-util/math.h>): Which crate replaces <mgba-util/math.h> (used by 17 units)?

> Research it against primary sources into rust/research/<mgba-util-math.h>.md before porting what uses it

**D48** (dependency <mgba/core/serialize.h>): Which crate replaces <mgba/core/serialize.h> (used by 17 units)?

> Research it against primary sources into rust/research/<mgba-core-serialize.h>.md before porting what uses it

**D49** (dependency <mgba/internal/gba/io.h>): Which crate replaces <mgba/internal/gba/io.h> (used by 17 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-io.h>.md before porting what uses it

**D50** (dependency <windows.h>): Which crate replaces <windows.h> (used by 16 units)?

> Research it against primary sources into rust/research/<windows.h>.md before porting what uses it

**D51** (dependency <QWidget>): Which crate replaces <QWidget> (used by 15 units)?

> Research it against primary sources into rust/research/<QWidget>.md before porting what uses it

**D52** (dependency <mgba/core/interface.h>): Which crate replaces <mgba/core/interface.h> (used by 14 units)?

> Research it against primary sources into rust/research/<mgba-core-interface.h>.md before porting what uses it

**D53** (dependency <mgba/gba/interface.h>): Which crate replaces <mgba/gba/interface.h> (used by 14 units)?

> Research it against primary sources into rust/research/<mgba-gba-interface.h>.md before porting what uses it

**D54** (dependency <QDialog>): Which crate replaces <QDialog> (used by 13 units)?

> Research it against primary sources into rust/research/<QDialog>.md before porting what uses it

**D55** (dependency <QList>): Which crate replaces <QList> (used by 13 units)?

> Research it against primary sources into rust/research/<QList>.md before porting what uses it

**D56** (dependency <mgba/core/version.h>): Which crate replaces <mgba/core/version.h> (used by 13 units)?

> Research it against primary sources into rust/research/<mgba-core-version.h>.md before porting what uses it

**D57** (dependency <mgba/internal/gb/io.h>): Which crate replaces <mgba/internal/gb/io.h> (used by 13 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-io.h>.md before porting what uses it

**D58** (dependency <mgba/internal/sm83/sm83.h>): Which crate replaces <mgba/internal/sm83/sm83.h> (used by 13 units)?

> Research it against primary sources into rust/research/<mgba-internal-sm83-sm83.h>.md before porting what uses it

**D59** (dependency <mgba/core/config.h>): Which crate replaces <mgba/core/config.h> (used by 12 units)?

> Research it against primary sources into rust/research/<mgba-core-config.h>.md before porting what uses it

**D60** (dependency <mgba/core/log.h>): Which crate replaces <mgba/core/log.h> (used by 12 units)?

> Research it against primary sources into rust/research/<mgba-core-log.h>.md before porting what uses it

**D61** (dependency <mgba/internal/arm/macros.h>): Which crate replaces <mgba/internal/arm/macros.h> (used by 12 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-macros.h>.md before porting what uses it

**D62** (dependency <mgba/internal/gba/input.h>): Which crate replaces <mgba/internal/gba/input.h> (used by 12 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-input.h>.md before porting what uses it

**D63** (dependency <QHash>): Which crate replaces <QHash> (used by 11 units)?

> Research it against primary sources into rust/research/<QHash>.md before porting what uses it

**D64** (dependency <mgba/core/cache-set.h>): Which crate replaces <mgba/core/cache-set.h> (used by 11 units)?

> Research it against primary sources into rust/research/<mgba-core-cache-set.h>.md before porting what uses it

**D65** (dependency <mgba-util/gui/font.h>): Which crate replaces <mgba-util/gui/font.h> (used by 10 units)?

> Research it against primary sources into rust/research/<mgba-util-gui-font.h>.md before porting what uses it

**D66** (dependency <mgba-util/image/png-io.h>): Which crate replaces <mgba-util/image/png-io.h> (used by 10 units)?

> Research it against primary sources into rust/research/<mgba-util-image-png-io.h>.md before porting what uses it

**D67** (dependency <mgba-util/table.h>): Which crate replaces <mgba-util/table.h> (used by 10 units)?

> Research it against primary sources into rust/research/<mgba-util-table.h>.md before porting what uses it

**D68** (dependency <mgba-util/vector.h>): Which crate replaces <mgba-util/vector.h> (used by 10 units)?

> Research it against primary sources into rust/research/<mgba-util-vector.h>.md before porting what uses it

**D69** (dependency <mgba/core/scripting.h>): Which crate replaces <mgba/core/scripting.h> (used by 10 units)?

> Research it against primary sources into rust/research/<mgba-core-scripting.h>.md before porting what uses it

**D70** (dependency <mgba/core/thread.h>): Which crate replaces <mgba/core/thread.h> (used by 10 units)?

> Research it against primary sources into rust/research/<mgba-core-thread.h>.md before porting what uses it

**D71** (dependency <mgba/internal/arm/isa-inlines.h>): Which crate replaces <mgba/internal/arm/isa-inlines.h> (used by 10 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-isa-inlines.h>.md before porting what uses it

**D72** (dependency <mgba/internal/gba/serialize.h>): Which crate replaces <mgba/internal/gba/serialize.h> (used by 10 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-serialize.h>.md before porting what uses it

**D73** (dependency <mgba/script/context.h>): Which crate replaces <mgba/script/context.h> (used by 10 units)?

> Research it against primary sources into rust/research/<mgba-script-context.h>.md before porting what uses it

**D74** (dependency <QVector>): Which crate replaces <QVector> (used by 9 units)?

> Research it against primary sources into rust/research/<QVector>.md before porting what uses it

**D75** (dependency <functional>): Which crate replaces <functional> (used by 9 units)?

> Research it against primary sources into rust/research/<functional>.md before porting what uses it

**D76** (dependency <malloc.h>): Which crate replaces <malloc.h> (used by 9 units)?

> Research it against primary sources into rust/research/<malloc.h>.md before porting what uses it

**D77** (dependency <mgba-util/patch.h>): Which crate replaces <mgba-util/patch.h> (used by 9 units)?

> Research it against primary sources into rust/research/<mgba-util-patch.h>.md before porting what uses it

**D78** (dependency <mgba/gb/interface.h>): Which crate replaces <mgba/gb/interface.h> (used by 9 units)?

> Research it against primary sources into rust/research/<mgba-gb-interface.h>.md before porting what uses it

**D79** (dependency <mgba/internal/debugger/cli-debugger.h>): Which crate replaces <mgba/internal/debugger/cli-debugger.h> (used by 9 units)?

> Research it against primary sources into rust/research/<mgba-internal-debugger-cli-debugger.h>.md before porting what uses it

**D80** (dependency <mgba/internal/debugger/symbols.h>): Which crate replaces <mgba/internal/debugger/symbols.h> (used by 9 units)?

> Research it against primary sources into rust/research/<mgba-internal-debugger-symbols.h>.md before porting what uses it

**D81** (dependency <QMutex>): Which crate replaces <QMutex> (used by 8 units)?

> Research it against primary sources into rust/research/<QMutex>.md before porting what uses it

**D82** (dependency <QString>): Which crate replaces <QString> (used by 8 units)?

> Research it against primary sources into rust/research/<QString>.md before porting what uses it

**D83** (dependency <mgba-util/crc32.h>): Which crate replaces <mgba-util/crc32.h> (used by 8 units)?

> Research it against primary sources into rust/research/<mgba-util-crc32.h>.md before porting what uses it

**D84** (dependency <mgba-util/gui.h>): Which crate replaces <mgba-util/gui.h> (used by 8 units)?

> Research it against primary sources into rust/research/<mgba-util-gui.h>.md before porting what uses it

**D85** (dependency <mgba/core/cheats.h>): Which crate replaces <mgba/core/cheats.h> (used by 8 units)?

> Research it against primary sources into rust/research/<mgba-core-cheats.h>.md before porting what uses it

**D86** (dependency <mgba/debugger/debugger.h>): Which crate replaces <mgba/debugger/debugger.h> (used by 8 units)?

> Research it against primary sources into rust/research/<mgba-debugger-debugger.h>.md before porting what uses it

**D87** (dependency <mgba/internal/gb/serialize.h>): Which crate replaces <mgba/internal/gb/serialize.h> (used by 8 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-serialize.h>.md before porting what uses it

**D88** (dependency <QSet>): Which crate replaces <QSet> (used by 7 units)?

> Research it against primary sources into rust/research/<QSet>.md before porting what uses it

**D89** (dependency <io.h>): Which crate replaces <io.h> (used by 7 units)?

> Research it against primary sources into rust/research/<io.h>.md before porting what uses it

**D90** (dependency <mgba-util/configuration.h>): Which crate replaces <mgba-util/configuration.h> (used by 7 units)?

> Research it against primary sources into rust/research/<mgba-util-configuration.h>.md before porting what uses it

**D91** (dependency <mgba-util/formatting.h>): Which crate replaces <mgba-util/formatting.h> (used by 7 units)?

> Research it against primary sources into rust/research/<mgba-util-formatting.h>.md before porting what uses it

**D92** (dependency <mgba-util/circle-buffer.h>): Which crate replaces <mgba-util/circle-buffer.h> (used by 6 units)?

> Research it against primary sources into rust/research/<mgba-util-circle-buffer.h>.md before porting what uses it

**D93** (dependency <mgba-util/gui/menu.h>): Which crate replaces <mgba-util/gui/menu.h> (used by 6 units)?

> Research it against primary sources into rust/research/<mgba-util-gui-menu.h>.md before porting what uses it

**D94** (dependency <mgba-util/hash.h>): Which crate replaces <mgba-util/hash.h> (used by 6 units)?

> Research it against primary sources into rust/research/<mgba-util-hash.h>.md before porting what uses it

**D95** (dependency <mgba-util/threading.h>): Which crate replaces <mgba-util/threading.h> (used by 6 units)?

> Research it against primary sources into rust/research/<mgba-util-threading.h>.md before porting what uses it

**D96** (dependency <mgba/internal/arm/decoder.h>): Which crate replaces <mgba/internal/arm/decoder.h> (used by 6 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-decoder.h>.md before porting what uses it

**D97** (dependency <mgba/internal/gb/mbc.h>): Which crate replaces <mgba/internal/gb/mbc.h> (used by 6 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-mbc.h>.md before porting what uses it

**D98** (dependency <mgba/script/macros.h>): Which crate replaces <mgba/script/macros.h> (used by 6 units)?

> Research it against primary sources into rust/research/<mgba-script-macros.h>.md before porting what uses it

**D99** (dependency <QImage>): Which crate replaces <QImage> (used by 5 units)?

> Research it against primary sources into rust/research/<QImage>.md before porting what uses it

**D100** (dependency <mgba-util/audio-buffer.h>): Which crate replaces <mgba-util/audio-buffer.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-util-audio-buffer.h>.md before porting what uses it

**D101** (dependency <mgba-util/audio-resampler.h>): Which crate replaces <mgba-util/audio-resampler.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-util-audio-resampler.h>.md before porting what uses it

**D102** (dependency <mgba-util/elf-read.h>): Which crate replaces <mgba-util/elf-read.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-util-elf-read.h>.md before porting what uses it

**D103** (dependency <mgba-util/gui/file-select.h>): Which crate replaces <mgba-util/gui/file-select.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-util-gui-file-select.h>.md before porting what uses it

**D104** (dependency <mgba-util/gui/font-metrics.h>): Which crate replaces <mgba-util/gui/font-metrics.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-util-gui-font-metrics.h>.md before porting what uses it

**D105** (dependency <mgba-util/image.h>): Which crate replaces <mgba-util/image.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-util-image.h>.md before porting what uses it

**D106** (dependency <mgba-util/platform/3ds/3ds-vfs.h>): Which crate replaces <mgba-util/platform/3ds/3ds-vfs.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-util-platform-3ds-3ds-vfs.h>.md before porting what uses it

**D107** (dependency <mgba-util/socket.h>): Which crate replaces <mgba-util/socket.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-util-socket.h>.md before porting what uses it

**D108** (dependency <mgba/core/sync.h>): Which crate replaces <mgba/core/sync.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-core-sync.h>.md before porting what uses it

**D109** (dependency <mgba/feature/commandline.h>): Which crate replaces <mgba/feature/commandline.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-feature-commandline.h>.md before porting what uses it

**D110** (dependency <mgba/feature/video-backend.h>): Which crate replaces <mgba/feature/video-backend.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-feature-video-backend.h>.md before porting what uses it

**D111** (dependency <mgba/gb/core.h>): Which crate replaces <mgba/gb/core.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-gb-core.h>.md before porting what uses it

**D112** (dependency <mgba/gba/core.h>): Which crate replaces <mgba/gba/core.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-gba-core.h>.md before porting what uses it

**D113** (dependency <mgba/internal/defines.h>): Which crate replaces <mgba/internal/defines.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-internal-defines.h>.md before porting what uses it

**D114** (dependency <mgba/internal/gb/video.h>): Which crate replaces <mgba/internal/gb/video.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-video.h>.md before porting what uses it

**D115** (dependency <mgba/internal/gba/dma.h>): Which crate replaces <mgba/internal/gba/dma.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-dma.h>.md before porting what uses it

**D116** (dependency <mgba/internal/gba/memory.h>): Which crate replaces <mgba/internal/gba/memory.h> (used by 5 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-memory.h>.md before porting what uses it

**D117** (dependency <3ds.h>): Which crate replaces <3ds.h> (used by 4 units)?

> Research it against primary sources into rust/research/<3ds.h>.md before porting what uses it

**D118** (dependency <QAbstractItemModel>): Which crate replaces <QAbstractItemModel> (used by 4 units)?

> Research it against primary sources into rust/research/<QAbstractItemModel>.md before porting what uses it

**D119** (dependency <QByteArray>): Which crate replaces <QByteArray> (used by 4 units)?

> Research it against primary sources into rust/research/<QByteArray>.md before porting what uses it

**D120** (dependency <QFile>): Which crate replaces <QFile> (used by 4 units)?

> Research it against primary sources into rust/research/<QFile>.md before porting what uses it

**D121** (dependency <QMap>): Which crate replaces <QMap> (used by 4 units)?

> Research it against primary sources into rust/research/<QMap>.md before porting what uses it

**D122** (dependency <QPixmap>): Which crate replaces <QPixmap> (used by 4 units)?

> Research it against primary sources into rust/research/<QPixmap>.md before porting what uses it

**D123** (dependency <QStringList>): Which crate replaces <QStringList> (used by 4 units)?

> Research it against primary sources into rust/research/<QStringList>.md before porting what uses it

**D124** (dependency <array>): Which crate replaces <array> (used by 4 units)?

> Research it against primary sources into rust/research/<array>.md before porting what uses it

**D125** (dependency <direct.h>): Which crate replaces <direct.h> (used by 4 units)?

> Research it against primary sources into rust/research/<direct.h>.md before porting what uses it

**D126** (dependency <mgba/core/input.h>): Which crate replaces <mgba/core/input.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-core-input.h>.md before porting what uses it

**D127** (dependency <mgba/core/tile-cache.h>): Which crate replaces <mgba/core/tile-cache.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-core-tile-cache.h>.md before porting what uses it

**D128** (dependency <mgba/core/timing.h>): Which crate replaces <mgba/core/timing.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-core-timing.h>.md before porting what uses it

**D129** (dependency <mgba/internal/arm/arm.h>): Which crate replaces <mgba/internal/arm/arm.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-arm.h>.md before porting what uses it

**D130** (dependency <mgba/internal/arm/debugger/debugger.h>): Which crate replaces <mgba/internal/arm/debugger/debugger.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-debugger-debugger.h>.md before porting what uses it

**D131** (dependency <mgba/internal/arm/decoder-inlines.h>): Which crate replaces <mgba/internal/arm/decoder-inlines.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-decoder-inlines.h>.md before porting what uses it

**D132** (dependency <mgba/internal/debugger/gdb-stub.h>): Which crate replaces <mgba/internal/debugger/gdb-stub.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-internal-debugger-gdb-stub.h>.md before porting what uses it

**D133** (dependency <mgba/internal/debugger/parser.h>): Which crate replaces <mgba/internal/debugger/parser.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-internal-debugger-parser.h>.md before porting what uses it

**D134** (dependency <mgba/internal/gba/audio.h>): Which crate replaces <mgba/internal/gba/audio.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-audio.h>.md before porting what uses it

**D135** (dependency <mgba/internal/gba/cheats.h>): Which crate replaces <mgba/internal/gba/cheats.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-cheats.h>.md before porting what uses it

**D136** (dependency <mgba/internal/gba/renderers/cache-set.h>): Which crate replaces <mgba/internal/gba/renderers/cache-set.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-renderers-cache-set.h>.md before porting what uses it

**D137** (dependency <mgba/internal/gba/video.h>): Which crate replaces <mgba/internal/gba/video.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-video.h>.md before porting what uses it

**D138** (dependency <mgba/script/base.h>): Which crate replaces <mgba/script/base.h> (used by 4 units)?

> Research it against primary sources into rust/research/<mgba-script-base.h>.md before porting what uses it

**D139** (dependency <sys/time.h>): Which crate replaces <sys/time.h> (used by 4 units)?

> Research it against primary sources into rust/research/<sys-time.h>.md before porting what uses it

**D140** (dependency <GLES3/gl3.h>): Which crate replaces <GLES3/gl3.h> (used by 3 units)?

> Research it against primary sources into rust/research/<GLES3-gl3.h>.md before porting what uses it

**D141** (dependency <QAbstractListModel>): Which crate replaces <QAbstractListModel> (used by 3 units)?

> Research it against primary sources into rust/research/<QAbstractListModel>.md before porting what uses it

**D142** (dependency <QColor>): Which crate replaces <QColor> (used by 3 units)?

> Research it against primary sources into rust/research/<QColor>.md before porting what uses it

**D143** (dependency <QElapsedTimer>): Which crate replaces <QElapsedTimer> (used by 3 units)?

> Research it against primary sources into rust/research/<QElapsedTimer>.md before porting what uses it

**D144** (dependency <QFont>): Which crate replaces <QFont> (used by 3 units)?

> Research it against primary sources into rust/research/<QFont>.md before porting what uses it

**D145** (dependency <QQueue>): Which crate replaces <QQueue> (used by 3 units)?

> Research it against primary sources into rust/research/<QQueue>.md before porting what uses it

**D146** (dependency <QSize>): Which crate replaces <QSize> (used by 3 units)?

> Research it against primary sources into rust/research/<QSize>.md before porting what uses it

**D147** (dependency <SDL.h>): Which crate replaces <SDL.h> (used by 3 units)?

> Research it against primary sources into rust/research/<SDL.h>.md before porting what uses it

**D148** (dependency <config.h>): Which crate replaces <config.h> (used by 3 units)?

> Research it against primary sources into rust/research/<config.h>.md before porting what uses it

**D149** (dependency <intrin.h>): Which crate replaces <intrin.h> (used by 3 units)?

> Research it against primary sources into rust/research/<intrin.h>.md before porting what uses it

**D150** (dependency <mgba-util/geometry.h>): Which crate replaces <mgba-util/geometry.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-util-geometry.h>.md before porting what uses it

**D151** (dependency <mgba-util/md5.h>): Which crate replaces <mgba-util/md5.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-util-md5.h>.md before porting what uses it

**D152** (dependency <mgba-util/patch/ips.h>): Which crate replaces <mgba-util/patch/ips.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-util-patch-ips.h>.md before porting what uses it

**D153** (dependency <mgba-util/platform/psp2/sce-vfs.h>): Which crate replaces <mgba-util/platform/psp2/sce-vfs.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-util-platform-psp2-sce-vfs.h>.md before porting what uses it

**D154** (dependency <mgba-util/sha1.h>): Which crate replaces <mgba-util/sha1.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-util-sha1.h>.md before porting what uses it

**D155** (dependency <mgba/core/map-cache.h>): Which crate replaces <mgba/core/map-cache.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-core-map-cache.h>.md before porting what uses it

**D156** (dependency <mgba/core/mem-search.h>): Which crate replaces <mgba/core/mem-search.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-core-mem-search.h>.md before porting what uses it

**D157** (dependency <mgba/feature/video-logger.h>): Which crate replaces <mgba/feature/video-logger.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-feature-video-logger.h>.md before porting what uses it

**D158** (dependency <mgba/internal/debugger/access-logger.h>): Which crate replaces <mgba/internal/debugger/access-logger.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-debugger-access-logger.h>.md before porting what uses it

**D159** (dependency <mgba/internal/debugger/stack-trace.h>): Which crate replaces <mgba/internal/debugger/stack-trace.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-debugger-stack-trace.h>.md before porting what uses it

**D160** (dependency <mgba/internal/gb/memory.h>): Which crate replaces <mgba/internal/gb/memory.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-memory.h>.md before porting what uses it

**D161** (dependency <mgba/internal/gb/overrides.h>): Which crate replaces <mgba/internal/gb/overrides.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-overrides.h>.md before porting what uses it

**D162** (dependency <mgba/internal/gb/renderers/cache-set.h>): Which crate replaces <mgba/internal/gb/renderers/cache-set.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-renderers-cache-set.h>.md before porting what uses it

**D163** (dependency <mgba/internal/gba/bios.h>): Which crate replaces <mgba/internal/gba/bios.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-bios.h>.md before porting what uses it

**D164** (dependency <mgba/internal/gba/overrides.h>): Which crate replaces <mgba/internal/gba/overrides.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-overrides.h>.md before porting what uses it

**D165** (dependency <mgba/internal/gba/savedata.h>): Which crate replaces <mgba/internal/gba/savedata.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-savedata.h>.md before porting what uses it

**D166** (dependency <mgba/internal/gba/sio.h>): Which crate replaces <mgba/internal/gba/sio.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-sio.h>.md before porting what uses it

**D167** (dependency <mgba/internal/script/types.h>): Which crate replaces <mgba/internal/script/types.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-script-types.h>.md before porting what uses it

**D168** (dependency <mgba/internal/sm83/debugger/debugger.h>): Which crate replaces <mgba/internal/sm83/debugger/debugger.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-internal-sm83-debugger-debugger.h>.md before porting what uses it

**D169** (dependency <mgba/script.h>): Which crate replaces <mgba/script.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-script.h>.md before porting what uses it

**D170** (dependency <mgba/script/console.h>): Which crate replaces <mgba/script/console.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-script-console.h>.md before porting what uses it

**D171** (dependency <mgba/script/input.h>): Which crate replaces <mgba/script/input.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-script-input.h>.md before porting what uses it

**D172** (dependency <mgba/script/types.h>): Which crate replaces <mgba/script/types.h> (used by 3 units)?

> Research it against primary sources into rust/research/<mgba-script-types.h>.md before porting what uses it

**D173** (dependency <process.h>): Which crate replaces <process.h> (used by 3 units)?

> Research it against primary sources into rust/research/<process.h>.md before porting what uses it

**D174** (dependency <psp2/io/stat.h>): Which crate replaces <psp2/io/stat.h> (used by 3 units)?

> Research it against primary sources into rust/research/<psp2-io-stat.h>.md before porting what uses it

**D175** (dependency <psp2/kernel/threadmgr.h>): Which crate replaces <psp2/kernel/threadmgr.h> (used by 3 units)?

> Research it against primary sources into rust/research/<psp2-kernel-threadmgr.h>.md before porting what uses it

**D176** (dependency <switch.h>): Which crate replaces <switch.h> (used by 3 units)?

> Research it against primary sources into rust/research/<switch.h>.md before porting what uses it

**D177** (dependency <sys/auxv.h>): Which crate replaces <sys/auxv.h> (used by 3 units)?

> Research it against primary sources into rust/research/<sys-auxv.h>.md before porting what uses it

**D178** (dependency <utime.h>): Which crate replaces <utime.h> (used by 3 units)?

> Research it against primary sources into rust/research/<utime.h>.md before porting what uses it

**D179** (dependency <vita2d.h>): Which crate replaces <vita2d.h> (used by 3 units)?

> Research it against primary sources into rust/research/<vita2d.h>.md before porting what uses it

**D180** (dependency <3ds/gpu/gx.h>): Which crate replaces <3ds/gpu/gx.h> (used by 2 units)?

> Research it against primary sources into rust/research/<3ds-gpu-gx.h>.md before porting what uses it

**D181** (dependency <PNG_ZLIB_HEADER>): Which crate replaces <PNG_ZLIB_HEADER> (used by 2 units)?

> Research it against primary sources into rust/research/<PNG_ZLIB_HEADER>.md before porting what uses it

**D182** (dependency <QDateTime>): Which crate replaces <QDateTime> (used by 2 units)?

> Research it against primary sources into rust/research/<QDateTime>.md before porting what uses it

**D183** (dependency <QLineEdit>): Which crate replaces <QLineEdit> (used by 2 units)?

> Research it against primary sources into rust/research/<QLineEdit>.md before porting what uses it

**D184** (dependency <QPointer>): Which crate replaces <QPointer> (used by 2 units)?

> Research it against primary sources into rust/research/<QPointer>.md before porting what uses it

**D185** (dependency <QReadWriteLock>): Which crate replaces <QReadWriteLock> (used by 2 units)?

> Research it against primary sources into rust/research/<QReadWriteLock>.md before porting what uses it

**D186** (dependency <QStaticText>): Which crate replaces <QStaticText> (used by 2 units)?

> Research it against primary sources into rust/research/<QStaticText>.md before porting what uses it

**D187** (dependency <QVariant>): Which crate replaces <QVariant> (used by 2 units)?

> Research it against primary sources into rust/research/<QVariant>.md before porting what uses it

**D188** (dependency <QWaitCondition>): Which crate replaces <QWaitCondition> (used by 2 units)?

> Research it against primary sources into rust/research/<QWaitCondition>.md before porting what uses it

**D189** (dependency <algorithm>): Which crate replaces <algorithm> (used by 2 units)?

> Research it against primary sources into rust/research/<algorithm>.md before porting what uses it

**D190** (dependency <alloc.h>): Which crate replaces <alloc.h> (used by 2 units)?

> Research it against primary sources into rust/research/<alloc.h>.md before porting what uses it

**D191** (dependency <arm64_neon.h>): Which crate replaces <arm64_neon.h> (used by 2 units)?

> Research it against primary sources into rust/research/<arm64_neon.h>.md before porting what uses it

**D192** (dependency <arm_neon.h>): Which crate replaces <arm_neon.h> (used by 2 units)?

> Research it against primary sources into rust/research/<arm_neon.h>.md before porting what uses it

**D193** (dependency <elf.h>): Which crate replaces <elf.h> (used by 2 units)?

> Research it against primary sources into rust/research/<elf.h>.md before porting what uses it

**D194** (dependency <epoxy/gl.h>): Which crate replaces <epoxy/gl.h> (used by 2 units)?

> Research it against primary sources into rust/research/<epoxy-gl.h>.md before porting what uses it

**D195** (dependency <fenv.h>): Which crate replaces <fenv.h> (used by 2 units)?

> Research it against primary sources into rust/research/<fenv.h>.md before porting what uses it

**D196** (dependency <malloc/malloc.h>): Which crate replaces <malloc/malloc.h> (used by 2 units)?

> Research it against primary sources into rust/research/<malloc-malloc.h>.md before porting what uses it

**D197** (dependency <mgba-util/convolve.h>): Which crate replaces <mgba-util/convolve.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-util-convolve.h>.md before porting what uses it

**D198** (dependency <mgba-util/patch/fast.h>): Which crate replaces <mgba-util/patch/fast.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-util-patch-fast.h>.md before porting what uses it

**D199** (dependency <mgba-util/ring-fifo.h>): Which crate replaces <mgba-util/ring-fifo.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-util-ring-fifo.h>.md before porting what uses it

**D200** (dependency <mgba-util/text-codec.h>): Which crate replaces <mgba-util/text-codec.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-util-text-codec.h>.md before porting what uses it

**D201** (dependency <mgba/core/library.h>): Which crate replaces <mgba/core/library.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-core-library.h>.md before porting what uses it

**D202** (dependency <mgba/core/lockstep.h>): Which crate replaces <mgba/core/lockstep.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-core-lockstep.h>.md before porting what uses it

**D203** (dependency <mgba/feature/proxy-backend.h>): Which crate replaces <mgba/feature/proxy-backend.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-feature-proxy-backend.h>.md before porting what uses it

**D204** (dependency <mgba/feature/thread-proxy.h>): Which crate replaces <mgba/feature/thread-proxy.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-feature-thread-proxy.h>.md before porting what uses it

**D205** (dependency <mgba/feature/updater.h>): Which crate replaces <mgba/feature/updater.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-feature-updater.h>.md before porting what uses it

**D206** (dependency <mgba/flags.h>): Which crate replaces <mgba/flags.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-flags.h>.md before porting what uses it

**D207** (dependency <mgba/internal/arm/debugger/cli-debugger.h>): Which crate replaces <mgba/internal/arm/debugger/cli-debugger.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-debugger-cli-debugger.h>.md before porting what uses it

**D208** (dependency <mgba/internal/arm/emitter-arm.h>): Which crate replaces <mgba/internal/arm/emitter-arm.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-emitter-arm.h>.md before porting what uses it

**D209** (dependency <mgba/internal/arm/emitter-thumb.h>): Which crate replaces <mgba/internal/arm/emitter-thumb.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-emitter-thumb.h>.md before porting what uses it

**D210** (dependency <mgba/internal/arm/isa-arm.h>): Which crate replaces <mgba/internal/arm/isa-arm.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-isa-arm.h>.md before porting what uses it

**D211** (dependency <mgba/internal/arm/isa-thumb.h>): Which crate replaces <mgba/internal/arm/isa-thumb.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-arm-isa-thumb.h>.md before porting what uses it

**D212** (dependency <mgba/internal/debugger/cli-el-backend.h>): Which crate replaces <mgba/internal/debugger/cli-el-backend.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-debugger-cli-el-backend.h>.md before porting what uses it

**D213** (dependency <mgba/internal/gb/cheats.h>): Which crate replaces <mgba/internal/gb/cheats.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-cheats.h>.md before porting what uses it

**D214** (dependency <mgba/internal/gb/debugger/cli.h>): Which crate replaces <mgba/internal/gb/debugger/cli.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-debugger-cli.h>.md before porting what uses it

**D215** (dependency <mgba/internal/gb/debugger/debugger.h>): Which crate replaces <mgba/internal/gb/debugger/debugger.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-debugger-debugger.h>.md before porting what uses it

**D216** (dependency <mgba/internal/gb/debugger/symbols.h>): Which crate replaces <mgba/internal/gb/debugger/symbols.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-debugger-symbols.h>.md before porting what uses it

**D217** (dependency <mgba/internal/gb/input.h>): Which crate replaces <mgba/internal/gb/input.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-input.h>.md before porting what uses it

**D218** (dependency <mgba/internal/gb/renderers/proxy.h>): Which crate replaces <mgba/internal/gb/renderers/proxy.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-renderers-proxy.h>.md before porting what uses it

**D219** (dependency <mgba/internal/gb/renderers/software.h>): Which crate replaces <mgba/internal/gb/renderers/software.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-renderers-software.h>.md before porting what uses it

**D220** (dependency <mgba/internal/gb/sio.h>): Which crate replaces <mgba/internal/gb/sio.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-sio.h>.md before porting what uses it

**D221** (dependency <mgba/internal/gb/sio/lockstep.h>): Which crate replaces <mgba/internal/gb/sio/lockstep.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-sio-lockstep.h>.md before porting what uses it

**D222** (dependency <mgba/internal/gb/sio/printer.h>): Which crate replaces <mgba/internal/gb/sio/printer.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-sio-printer.h>.md before porting what uses it

**D223** (dependency <mgba/internal/gb/timer.h>): Which crate replaces <mgba/internal/gb/timer.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gb-timer.h>.md before porting what uses it

**D224** (dependency <mgba/internal/gba/cart/ereader.h>): Which crate replaces <mgba/internal/gba/cart/ereader.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-cart-ereader.h>.md before porting what uses it

**D225** (dependency <mgba/internal/gba/cart/gpio.h>): Which crate replaces <mgba/internal/gba/cart/gpio.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-cart-gpio.h>.md before porting what uses it

**D226** (dependency <mgba/internal/gba/debugger/cli.h>): Which crate replaces <mgba/internal/gba/debugger/cli.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-debugger-cli.h>.md before porting what uses it

**D227** (dependency <mgba/internal/gba/renderers/gl.h>): Which crate replaces <mgba/internal/gba/renderers/gl.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-renderers-gl.h>.md before porting what uses it

**D228** (dependency <mgba/internal/gba/renderers/proxy.h>): Which crate replaces <mgba/internal/gba/renderers/proxy.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-renderers-proxy.h>.md before porting what uses it

**D229** (dependency <mgba/internal/gba/renderers/video-software.h>): Which crate replaces <mgba/internal/gba/renderers/video-software.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-renderers-video-software.h>.md before porting what uses it

**D230** (dependency <mgba/internal/gba/sio/dolphin.h>): Which crate replaces <mgba/internal/gba/sio/dolphin.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-sio-dolphin.h>.md before porting what uses it

**D231** (dependency <mgba/internal/gba/sio/lockstep.h>): Which crate replaces <mgba/internal/gba/sio/lockstep.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-gba-sio-lockstep.h>.md before porting what uses it

**D232** (dependency <mgba/internal/script/lua.h>): Which crate replaces <mgba/internal/script/lua.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-script-lua.h>.md before porting what uses it

**D233** (dependency <mgba/internal/script/socket.h>): Which crate replaces <mgba/internal/script/socket.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-script-socket.h>.md before porting what uses it

**D234** (dependency <mgba/internal/sm83/debugger/cli-debugger.h>): Which crate replaces <mgba/internal/sm83/debugger/cli-debugger.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-sm83-debugger-cli-debugger.h>.md before porting what uses it

**D235** (dependency <mgba/internal/sm83/decoder.h>): Which crate replaces <mgba/internal/sm83/decoder.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-sm83-decoder.h>.md before porting what uses it

**D236** (dependency <mgba/internal/sm83/emitter-sm83.h>): Which crate replaces <mgba/internal/sm83/emitter-sm83.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-sm83-emitter-sm83.h>.md before porting what uses it

**D237** (dependency <mgba/internal/sm83/isa-sm83.h>): Which crate replaces <mgba/internal/sm83/isa-sm83.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-internal-sm83-isa-sm83.h>.md before porting what uses it

**D238** (dependency <mgba/script/canvas.h>): Which crate replaces <mgba/script/canvas.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-script-canvas.h>.md before porting what uses it

**D239** (dependency <mgba/script/storage.h>): Which crate replaces <mgba/script/storage.h> (used by 2 units)?

> Research it against primary sources into rust/research/<mgba-script-storage.h>.md before porting what uses it

**D240** (dependency <psp2/appmgr.h>): Which crate replaces <psp2/appmgr.h> (used by 2 units)?

> Research it against primary sources into rust/research/<psp2-appmgr.h>.md before porting what uses it

**D241** (dependency <psp2/ctrl.h>): Which crate replaces <psp2/ctrl.h> (used by 2 units)?

> Research it against primary sources into rust/research/<psp2-ctrl.h>.md before porting what uses it

**D242** (dependency <psp2/display.h>): Which crate replaces <psp2/display.h> (used by 2 units)?

> Research it against primary sources into rust/research/<psp2-display.h>.md before porting what uses it

**D243** (dependency <psp2/kernel/processmgr.h>): Which crate replaces <psp2/kernel/processmgr.h> (used by 2 units)?

> Research it against primary sources into rust/research/<psp2-kernel-processmgr.h>.md before porting what uses it

**D244** (dependency <psp2/kernel/sysmem.h>): Which crate replaces <psp2/kernel/sysmem.h> (used by 2 units)?

> Research it against primary sources into rust/research/<psp2-kernel-sysmem.h>.md before porting what uses it

**D245** (dependency <psp2/touch.h>): Which crate replaces <psp2/touch.h> (used by 2 units)?

> Research it against primary sources into rust/research/<psp2-touch.h>.md before porting what uses it

**D246** (dependency <shlwapi.h>): Which crate replaces <shlwapi.h> (used by 2 units)?

> Research it against primary sources into rust/research/<shlwapi.h>.md before porting what uses it

**D247** (dependency <strsafe.h>): Which crate replaces <strsafe.h> (used by 2 units)?

> Research it against primary sources into rust/research/<strsafe.h>.md before porting what uses it

**D248** (dependency <sys/ioctl.h>): Which crate replaces <sys/ioctl.h> (used by 2 units)?

> Research it against primary sources into rust/research/<sys-ioctl.h>.md before porting what uses it

**D249** (dependency <sys/iosupport.h>): Which crate replaces <sys/iosupport.h> (used by 2 units)?

> Research it against primary sources into rust/research/<sys-iosupport.h>.md before porting what uses it

**D250** (dependency <3ds/archive.h>): Which crate replaces <3ds/archive.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<3ds-archive.h>.md before porting what uses it

**D251** (dependency <3ds/gpu/gpu.h>): Which crate replaces <3ds/gpu/gpu.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<3ds-gpu-gpu.h>.md before porting what uses it

**D252** (dependency <3ds/thread.h>): Which crate replaces <3ds/thread.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<3ds-thread.h>.md before porting what uses it

**D253** (dependency <CoreFoundation/CFBundle.h>): Which crate replaces <CoreFoundation/CFBundle.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<CoreFoundation-CFBundle.h>.md before porting what uses it

**D254** (dependency <CoreFoundation/CFString.h>): Which crate replaces <CoreFoundation/CFString.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<CoreFoundation-CFString.h>.md before porting what uses it

**D255** (dependency <CoreFoundation/CFURL.h>): Which crate replaces <CoreFoundation/CFURL.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<CoreFoundation-CFURL.h>.md before porting what uses it

**D256** (dependency <EGL/egl.h>): Which crate replaces <EGL/egl.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<EGL-egl.h>.md before porting what uses it

**D257** (dependency <FT_FREETYPE_H>): Which crate replaces <FT_FREETYPE_H> (used by 1 unit)?

> Research it against primary sources into rust/research/<FT_FREETYPE_H>.md before porting what uses it

**D258** (dependency <FT_MODULE_H>): Which crate replaces <FT_MODULE_H> (used by 1 unit)?

> Research it against primary sources into rust/research/<FT_MODULE_H>.md before porting what uses it

**D259** (dependency <FT_STROKER_H>): Which crate replaces <FT_STROKER_H> (used by 1 unit)?

> Research it against primary sources into rust/research/<FT_STROKER_H>.md before porting what uses it

**D260** (dependency <FindDirectory.h>): Which crate replaces <FindDirectory.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<FindDirectory.h>.md before porting what uses it

**D261** (dependency <GL/gl.h>): Which crate replaces <GL/gl.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<GL-gl.h>.md before porting what uses it

**D262** (dependency <GL/glext.h>): Which crate replaces <GL/glext.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<GL-glext.h>.md before porting what uses it

**D263** (dependency <GLES2/gl2.h>): Which crate replaces <GLES2/gl2.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<GLES2-gl2.h>.md before porting what uses it

**D264** (dependency <GLES3/gl31.h>): Which crate replaces <GLES3/gl31.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<GLES3-gl31.h>.md before porting what uses it

**D265** (dependency <INC_STRINGIFY(SQLITE_CUSTOM_INCLUDE)>): Which crate replaces <INC_STRINGIFY(SQLITE_CUSTOM_INCLUDE)> (used by 1 unit)?

> Research it against primary sources into rust/research/<INC_STRINGIFY(SQLITE_CUSTOM_INCLUDE)>.md before porting what uses it

**D266** (dependency <OS.h>): Which crate replaces <OS.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<OS.h>.md before porting what uses it

**D267** (dependency <OpenGL/gl.h>): Which crate replaces <OpenGL/gl.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<OpenGL-gl.h>.md before porting what uses it

**D268** (dependency <OpenGL/gl3.h>): Which crate replaces <OpenGL/gl3.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<OpenGL-gl3.h>.md before porting what uses it

**D269** (dependency <PNG_ARM_NEON_FILE>): Which crate replaces <PNG_ARM_NEON_FILE> (used by 1 unit)?

> Research it against primary sources into rust/research/<PNG_ARM_NEON_FILE>.md before porting what uses it

**D270** (dependency <PNG_MIPS_MMI_FILE>): Which crate replaces <PNG_MIPS_MMI_FILE> (used by 1 unit)?

> Research it against primary sources into rust/research/<PNG_MIPS_MMI_FILE>.md before porting what uses it

**D271** (dependency <PNG_MIPS_MSA_FILE>): Which crate replaces <PNG_MIPS_MSA_FILE> (used by 1 unit)?

> Research it against primary sources into rust/research/<PNG_MIPS_MSA_FILE>.md before porting what uses it

**D272** (dependency <PNG_POWERPC_VSX_FILE>): Which crate replaces <PNG_POWERPC_VSX_FILE> (used by 1 unit)?

> Research it against primary sources into rust/research/<PNG_POWERPC_VSX_FILE>.md before porting what uses it

**D273** (dependency <QAbstractButton>): Which crate replaces <QAbstractButton> (used by 1 unit)?

> Research it against primary sources into rust/research/<QAbstractButton>.md before porting what uses it

**D274** (dependency <QAbstractScrollArea>): Which crate replaces <QAbstractScrollArea> (used by 1 unit)?

> Research it against primary sources into rust/research/<QAbstractScrollArea>.md before porting what uses it

**D275** (dependency <QAbstractVideoSurface>): Which crate replaces <QAbstractVideoSurface> (used by 1 unit)?

> Research it against primary sources into rust/research/<QAbstractVideoSurface>.md before porting what uses it

**D276** (dependency <QAction>): Which crate replaces <QAction> (used by 1 unit)?

> Research it against primary sources into rust/research/<QAction>.md before porting what uses it

**D277** (dependency <QApplication>): Which crate replaces <QApplication> (used by 1 unit)?

> Research it against primary sources into rust/research/<QApplication>.md before porting what uses it

**D278** (dependency <QAtomicInt>): Which crate replaces <QAtomicInt> (used by 1 unit)?

> Research it against primary sources into rust/research/<QAtomicInt>.md before porting what uses it

**D279** (dependency <QAtomicInteger>): Which crate replaces <QAtomicInteger> (used by 1 unit)?

> Research it against primary sources into rust/research/<QAtomicInteger>.md before porting what uses it

**D280** (dependency <QAudioFormat>): Which crate replaces <QAudioFormat> (used by 1 unit)?

> Research it against primary sources into rust/research/<QAudioFormat>.md before porting what uses it

**D281** (dependency <QAudioOutput>): Which crate replaces <QAudioOutput> (used by 1 unit)?

> Research it against primary sources into rust/research/<QAudioOutput>.md before porting what uses it

**D282** (dependency <QAudioSink>): Which crate replaces <QAudioSink> (used by 1 unit)?

> Research it against primary sources into rust/research/<QAudioSink>.md before porting what uses it

**D283** (dependency <QBitmap>): Which crate replaces <QBitmap> (used by 1 unit)?

> Research it against primary sources into rust/research/<QBitmap>.md before porting what uses it

**D284** (dependency <QCamera>): Which crate replaces <QCamera> (used by 1 unit)?

> Research it against primary sources into rust/research/<QCamera>.md before porting what uses it

**D285** (dependency <QDataStream>): Which crate replaces <QDataStream> (used by 1 unit)?

> Research it against primary sources into rust/research/<QDataStream>.md before porting what uses it

**D286** (dependency <QEvent>): Which crate replaces <QEvent> (used by 1 unit)?

> Research it against primary sources into rust/research/<QEvent>.md before porting what uses it

**D287** (dependency <QFileDevice>): Which crate replaces <QFileDevice> (used by 1 unit)?

> Research it against primary sources into rust/research/<QFileDevice>.md before porting what uses it

**D288** (dependency <QFileDialog>): Which crate replaces <QFileDialog> (used by 1 unit)?

> Research it against primary sources into rust/research/<QFileDialog>.md before porting what uses it

**D289** (dependency <QFileInfo>): Which crate replaces <QFileInfo> (used by 1 unit)?

> Research it against primary sources into rust/research/<QFileInfo>.md before porting what uses it

**D290** (dependency <QGroupBox>): Which crate replaces <QGroupBox> (used by 1 unit)?

> Research it against primary sources into rust/research/<QGroupBox>.md before porting what uses it

**D291** (dependency <QHeaderView>): Which crate replaces <QHeaderView> (used by 1 unit)?

> Research it against primary sources into rust/research/<QHeaderView>.md before porting what uses it

**D292** (dependency <QHostAddress>): Which crate replaces <QHostAddress> (used by 1 unit)?

> Research it against primary sources into rust/research/<QHostAddress>.md before porting what uses it

**D293** (dependency <QIODevice>): Which crate replaces <QIODevice> (used by 1 unit)?

> Research it against primary sources into rust/research/<QIODevice>.md before porting what uses it

**D294** (dependency <QIcon>): Which crate replaces <QIcon> (used by 1 unit)?

> Research it against primary sources into rust/research/<QIcon>.md before porting what uses it

**D295** (dependency <QKeySequence>): Which crate replaces <QKeySequence> (used by 1 unit)?

> Research it against primary sources into rust/research/<QKeySequence>.md before porting what uses it

**D296** (dependency <QLabel>): Which crate replaces <QLabel> (used by 1 unit)?

> Research it against primary sources into rust/research/<QLabel>.md before porting what uses it

**D297** (dependency <QListWidget>): Which crate replaces <QListWidget> (used by 1 unit)?

> Research it against primary sources into rust/research/<QListWidget>.md before porting what uses it

**D298** (dependency <QLoggingCategory>): Which crate replaces <QLoggingCategory> (used by 1 unit)?

> Research it against primary sources into rust/research/<QLoggingCategory>.md before porting what uses it

**D299** (dependency <QMainWindow>): Which crate replaces <QMainWindow> (used by 1 unit)?

> Research it against primary sources into rust/research/<QMainWindow>.md before porting what uses it

**D300** (dependency <QMediaCaptureSession>): Which crate replaces <QMediaCaptureSession> (used by 1 unit)?

> Research it against primary sources into rust/research/<QMediaCaptureSession>.md before porting what uses it

**D301** (dependency <QMenu>): Which crate replaces <QMenu> (used by 1 unit)?

> Research it against primary sources into rust/research/<QMenu>.md before porting what uses it

**D302** (dependency <QMouseEvent>): Which crate replaces <QMouseEvent> (used by 1 unit)?

> Research it against primary sources into rust/research/<QMouseEvent>.md before porting what uses it

**D303** (dependency <QMultiMap>): Which crate replaces <QMultiMap> (used by 1 unit)?

> Research it against primary sources into rust/research/<QMultiMap>.md before porting what uses it

**D304** (dependency <QNetworkAccessManager>): Which crate replaces <QNetworkAccessManager> (used by 1 unit)?

> Research it against primary sources into rust/research/<QNetworkAccessManager>.md before porting what uses it

**D305** (dependency <QNetworkReply>): Which crate replaces <QNetworkReply> (used by 1 unit)?

> Research it against primary sources into rust/research/<QNetworkReply>.md before porting what uses it

**D306** (dependency <QOffscreenSurface>): Which crate replaces <QOffscreenSurface> (used by 1 unit)?

> Research it against primary sources into rust/research/<QOffscreenSurface>.md before porting what uses it

**D307** (dependency <QOpenGLContext>): Which crate replaces <QOpenGLContext> (used by 1 unit)?

> Research it against primary sources into rust/research/<QOpenGLContext>.md before porting what uses it

**D308** (dependency <QOpenGLShaderProgram>): Which crate replaces <QOpenGLShaderProgram> (used by 1 unit)?

> Research it against primary sources into rust/research/<QOpenGLShaderProgram>.md before porting what uses it

**D309** (dependency <QOpenGLVertexArrayObject>): Which crate replaces <QOpenGLVertexArrayObject> (used by 1 unit)?

> Research it against primary sources into rust/research/<QOpenGLVertexArrayObject>.md before porting what uses it

**D310** (dependency <QOpenGLWidget>): Which crate replaces <QOpenGLWidget> (used by 1 unit)?

> Research it against primary sources into rust/research/<QOpenGLWidget>.md before porting what uses it

**D311** (dependency <QPainter>): Which crate replaces <QPainter> (used by 1 unit)?

> Research it against primary sources into rust/research/<QPainter>.md before porting what uses it

**D312** (dependency <QPair>): Which crate replaces <QPair> (used by 1 unit)?

> Research it against primary sources into rust/research/<QPair>.md before porting what uses it

**D313** (dependency <QPicture>): Which crate replaces <QPicture> (used by 1 unit)?

> Research it against primary sources into rust/research/<QPicture>.md before porting what uses it

**D314** (dependency <QPlainTextEdit>): Which crate replaces <QPlainTextEdit> (used by 1 unit)?

> Research it against primary sources into rust/research/<QPlainTextEdit>.md before porting what uses it

**D315** (dependency <QProcess>): Which crate replaces <QProcess> (used by 1 unit)?

> Research it against primary sources into rust/research/<QProcess>.md before porting what uses it

**D316** (dependency <QRect>): Which crate replaces <QRect> (used by 1 unit)?

> Research it against primary sources into rust/research/<QRect>.md before porting what uses it

**D317** (dependency <QRunnable>): Which crate replaces <QRunnable> (used by 1 unit)?

> Research it against primary sources into rust/research/<QRunnable>.md before porting what uses it

**D318** (dependency <QSettings>): Which crate replaces <QSettings> (used by 1 unit)?

> Research it against primary sources into rust/research/<QSettings>.md before porting what uses it

**D319** (dependency <QStackedWidget>): Which crate replaces <QStackedWidget> (used by 1 unit)?

> Research it against primary sources into rust/research/<QStackedWidget>.md before porting what uses it

**D320** (dependency <QStringListModel>): Which crate replaces <QStringListModel> (used by 1 unit)?

> Research it against primary sources into rust/research/<QStringListModel>.md before porting what uses it

**D321** (dependency <QStyledItemDelegate>): Which crate replaces <QStyledItemDelegate> (used by 1 unit)?

> Research it against primary sources into rust/research/<QStyledItemDelegate>.md before porting what uses it

**D322** (dependency <QTextCursor>): Which crate replaces <QTextCursor> (used by 1 unit)?

> Research it against primary sources into rust/research/<QTextCursor>.md before porting what uses it

**D323** (dependency <QTextDocument>): Which crate replaces <QTextDocument> (used by 1 unit)?

> Research it against primary sources into rust/research/<QTextDocument>.md before porting what uses it

**D324** (dependency <QTextStream>): Which crate replaces <QTextStream> (used by 1 unit)?

> Research it against primary sources into rust/research/<QTextStream>.md before porting what uses it

**D325** (dependency <QThread>): Which crate replaces <QThread> (used by 1 unit)?

> Research it against primary sources into rust/research/<QThread>.md before porting what uses it

**D326** (dependency <QThreadPool>): Which crate replaces <QThreadPool> (used by 1 unit)?

> Research it against primary sources into rust/research/<QThreadPool>.md before porting what uses it

**D327** (dependency <QTransform>): Which crate replaces <QTransform> (used by 1 unit)?

> Research it against primary sources into rust/research/<QTransform>.md before porting what uses it

**D328** (dependency <QTreeView>): Which crate replaces <QTreeView> (used by 1 unit)?

> Research it against primary sources into rust/research/<QTreeView>.md before porting what uses it

**D329** (dependency <QUrl>): Which crate replaces <QUrl> (used by 1 unit)?

> Research it against primary sources into rust/research/<QUrl>.md before porting what uses it

**D330** (dependency <QValidator>): Which crate replaces <QValidator> (used by 1 unit)?

> Research it against primary sources into rust/research/<QValidator>.md before porting what uses it

**D331** (dependency <QVideoFrame>): Which crate replaces <QVideoFrame> (used by 1 unit)?

> Research it against primary sources into rust/research/<QVideoFrame>.md before porting what uses it

**D332** (dependency <QVideoFrameFormat>): Which crate replaces <QVideoFrameFormat> (used by 1 unit)?

> Research it against primary sources into rust/research/<QVideoFrameFormat>.md before porting what uses it

**D333** (dependency <QVideoSink>): Which crate replaces <QVideoSink> (used by 1 unit)?

> Research it against primary sources into rust/research/<QVideoSink>.md before porting what uses it

**D334** (dependency <QVideoSurfaceFormat>): Which crate replaces <QVideoSurfaceFormat> (used by 1 unit)?

> Research it against primary sources into rust/research/<QVideoSurfaceFormat>.md before porting what uses it

**D335** (dependency <QtDebug>): Which crate replaces <QtDebug> (used by 1 unit)?

> Research it against primary sources into rust/research/<QtDebug>.md before porting what uses it

**D336** (dependency <TargetConditionals.h>): Which crate replaces <TargetConditionals.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<TargetConditionals.h>.md before porting what uses it

**D337** (dependency <Windows.h>): Which crate replaces <Windows.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<Windows.h>.md before porting what uses it

**D338** (dependency <X11/Xlib.h>): Which crate replaces <X11/Xlib.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<X11-Xlib.h>.md before porting what uses it

**D339** (dependency <X11/Xos.h>): Which crate replaces <X11/Xos.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<X11-Xos.h>.md before porting what uses it

**D340** (dependency <X11/Xutil.h>): Which crate replaces <X11/Xutil.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<X11-Xutil.h>.md before porting what uses it

**D341** (dependency <X11/keysym.h>): Which crate replaces <X11/keysym.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<X11-keysym.h>.md before porting what uses it

**D342** (dependency <altivec.h>): Which crate replaces <altivec.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<altivec.h>.md before porting what uses it

**D343** (dependency <asm/hwcap.h>): Which crate replaces <asm/hwcap.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<asm-hwcap.h>.md before porting what uses it

**D344** (dependency <atomic>): Which crate replaces <atomic> (used by 1 unit)?

> Research it against primary sources into rust/research/<atomic>.md before porting what uses it

**D345** (dependency <cassert>): Which crate replaces <cassert> (used by 1 unit)?

> Research it against primary sources into rust/research/<cassert>.md before porting what uses it

**D346** (dependency <cexcept.h>): Which crate replaces <cexcept.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<cexcept.h>.md before porting what uses it

**D347** (dependency <citro3d.h>): Which crate replaces <citro3d.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<citro3d.h>.md before porting what uses it

**D348** (dependency <cmath>): Which crate replaces <cmath> (used by 1 unit)?

> Research it against primary sources into rust/research/<cmath>.md before porting what uses it

**D349** (dependency <cmnintrin.h>): Which crate replaces <cmnintrin.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<cmnintrin.h>.md before porting what uses it

**D350** (dependency <commdlg.h>): Which crate replaces <commdlg.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<commdlg.h>.md before porting what uses it

**D351** (dependency <conio.h>): Which crate replaces <conio.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<conio.h>.md before porting what uses it

**D352** (dependency <cpu-features.h>): Which crate replaces <cpu-features.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<cpu-features.h>.md before porting what uses it

**D353** (dependency <crtdbg.h>): Which crate replaces <crtdbg.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<crtdbg.h>.md before porting what uses it

**D354** (dependency <crtdefs.h>): Which crate replaces <crtdefs.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<crtdefs.h>.md before porting what uses it

**D355** (dependency <cstdio>): Which crate replaces <cstdio> (used by 1 unit)?

> Research it against primary sources into rust/research/<cstdio>.md before porting what uses it

**D356** (dependency <cstdlib>): Which crate replaces <cstdlib> (used by 1 unit)?

> Research it against primary sources into rust/research/<cstdlib>.md before porting what uses it

**D357** (dependency <cstring>): Which crate replaces <cstring> (used by 1 unit)?

> Research it against primary sources into rust/research/<cstring>.md before porting what uses it

**D358** (dependency <emmintrin.h>): Which crate replaces <emmintrin.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<emmintrin.h>.md before porting what uses it

**D359** (dependency <endian.h>): Which crate replaces <endian.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<endian.h>.md before porting what uses it

**D360** (dependency <fat.h>): Which crate replaces <fat.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<fat.h>.md before porting what uses it

**D361** (dependency <fstream.h>): Which crate replaces <fstream.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<fstream.h>.md before porting what uses it

**D362** (dependency <ft2build.h>): Which crate replaces <ft2build.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<ft2build.h>.md before porting what uses it

**D363** (dependency <gba_types.h>): Which crate replaces <gba_types.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<gba_types.h>.md before porting what uses it

**D364** (dependency <gccore.h>): Which crate replaces <gccore.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<gccore.h>.md before porting what uses it

**D365** (dependency <immintrin.h>): Which crate replaces <immintrin.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<immintrin.h>.md before porting what uses it

**D366** (dependency <iosfwd>): Which crate replaces <iosfwd> (used by 1 unit)?

> Research it against primary sources into rust/research/<iosfwd>.md before porting what uses it

**D367** (dependency <istream>): Which crate replaces <istream> (used by 1 unit)?

> Research it against primary sources into rust/research/<istream>.md before porting what uses it

**D368** (dependency <iterator>): Which crate replaces <iterator> (used by 1 unit)?

> Research it against primary sources into rust/research/<iterator>.md before porting what uses it

**D369** (dependency <jemalloc/jemalloc.h>): Which crate replaces <jemalloc/jemalloc.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<jemalloc-jemalloc.h>.md before porting what uses it

**D370** (dependency <json.h>): Which crate replaces <json.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<json.h>.md before porting what uses it

**D371** (dependency <lauxlib.h>): Which crate replaces <lauxlib.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<lauxlib.h>.md before porting what uses it

**D372** (dependency <libavresample/avresample.h>): Which crate replaces <libavresample/avresample.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<libavresample-avresample.h>.md before porting what uses it

**D373** (dependency <libkern/OSAtomic.h>): Which crate replaces <libkern/OSAtomic.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<libkern-OSAtomic.h>.md before porting what uses it

**D374** (dependency <limits>): Which crate replaces <limits> (used by 1 unit)?

> Research it against primary sources into rust/research/<limits>.md before porting what uses it

**D375** (dependency <lsxintrin.h>): Which crate replaces <lsxintrin.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<lsxintrin.h>.md before porting what uses it

**D376** (dependency <lualib.h>): Which crate replaces <lualib.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<lualib.h>.md before porting what uses it

**D377** (dependency <m68881.h>): Which crate replaces <m68881.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<m68881.h>.md before porting what uses it

**D378** (dependency <malloc_np.h>): Which crate replaces <malloc_np.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<malloc_np.h>.md before porting what uses it

**D379** (dependency <mem.h>): Which crate replaces <mem.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mem.h>.md before porting what uses it

**D380** (dependency <mgba-util/dllexports.h>): Which crate replaces <mgba-util/dllexports.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-dllexports.h>.md before porting what uses it

**D381** (dependency <mgba-util/image/export.h>): Which crate replaces <mgba-util/image/export.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-image-export.h>.md before porting what uses it

**D382** (dependency <mgba-util/interpolator.h>): Which crate replaces <mgba-util/interpolator.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-interpolator.h>.md before porting what uses it

**D383** (dependency <mgba-util/patch/ups.h>): Which crate replaces <mgba-util/patch/ups.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-patch-ups.h>.md before porting what uses it

**D384** (dependency <mgba-util/platform/3ds/threading.h>): Which crate replaces <mgba-util/platform/3ds/threading.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-platform-3ds-threading.h>.md before porting what uses it

**D385** (dependency <mgba-util/platform/posix/threading.h>): Which crate replaces <mgba-util/platform/posix/threading.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-platform-posix-threading.h>.md before porting what uses it

**D386** (dependency <mgba-util/platform/psp2/threading.h>): Which crate replaces <mgba-util/platform/psp2/threading.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-platform-psp2-threading.h>.md before porting what uses it

**D387** (dependency <mgba-util/platform/switch/threading.h>): Which crate replaces <mgba-util/platform/switch/threading.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-platform-switch-threading.h>.md before porting what uses it

**D388** (dependency <mgba-util/platform/windows/getopt.h>): Which crate replaces <mgba-util/platform/windows/getopt.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-platform-windows-getopt.h>.md before porting what uses it

**D389** (dependency <mgba-util/platform/windows/threading.h>): Which crate replaces <mgba-util/platform/windows/threading.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-util-platform-windows-threading.h>.md before porting what uses it

**D390** (dependency <mgba.h>): Which crate replaces <mgba.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba.h>.md before porting what uses it

**D391** (dependency <mgba/core/bitmap-cache.h>): Which crate replaces <mgba/core/bitmap-cache.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-core-bitmap-cache.h>.md before porting what uses it

**D392** (dependency <mgba/core/directories.h>): Which crate replaces <mgba/core/directories.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-core-directories.h>.md before porting what uses it

**D393** (dependency <mgba/core/rewind.h>): Which crate replaces <mgba/core/rewind.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-core-rewind.h>.md before porting what uses it

**D394** (dependency <mgba/internal/arm/debugger/memory-debugger.h>): Which crate replaces <mgba/internal/arm/debugger/memory-debugger.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-internal-arm-debugger-memory-debugger.h>.md before porting what uses it

**D395** (dependency <mgba/internal/gb/audio.h>): Which crate replaces <mgba/internal/gb/audio.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-internal-gb-audio.h>.md before porting what uses it

**D396** (dependency <mgba/internal/gba/cart/matrix.h>): Which crate replaces <mgba/internal/gba/cart/matrix.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-internal-gba-cart-matrix.h>.md before porting what uses it

**D397** (dependency <mgba/internal/gba/cart/unlicensed.h>): Which crate replaces <mgba/internal/gba/cart/unlicensed.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-internal-gba-cart-unlicensed.h>.md before porting what uses it

**D398** (dependency <mgba/internal/gba/renderers/common.h>): Which crate replaces <mgba/internal/gba/renderers/common.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-internal-gba-renderers-common.h>.md before porting what uses it

**D399** (dependency <mgba/internal/gba/sharkport.h>): Which crate replaces <mgba/internal/gba/sharkport.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-internal-gba-sharkport.h>.md before porting what uses it

**D400** (dependency <mgba/internal/gba/sio/gbp.h>): Which crate replaces <mgba/internal/gba/sio/gbp.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-internal-gba-sio-gbp.h>.md before porting what uses it

**D401** (dependency <mgba/internal/gba/timer.h>): Which crate replaces <mgba/internal/gba/timer.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-internal-gba-timer.h>.md before porting what uses it

**D402** (dependency <mgba/internal/sm83/debugger/memory-debugger.h>): Which crate replaces <mgba/internal/sm83/debugger/memory-debugger.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<mgba-internal-sm83-debugger-memory-debugger.h>.md before porting what uses it

**D403** (dependency <minizip/unzip.h>): Which crate replaces <minizip/unzip.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<minizip-unzip.h>.md before porting what uses it

**D404** (dependency <minizip/zip.h>): Which crate replaces <minizip/zip.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<minizip-zip.h>.md before porting what uses it

**D405** (dependency <msa.h>): Which crate replaces <msa.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<msa.h>.md before porting what uses it

**D406** (dependency <new>): Which crate replaces <new> (used by 1 unit)?

> Research it against primary sources into rust/research/<new>.md before porting what uses it

**D407** (dependency <nmmintrin.h>): Which crate replaces <nmmintrin.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<nmmintrin.h>.md before porting what uses it

**D408** (dependency <ogc/machine/processor.h>): Which crate replaces <ogc/machine/processor.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<ogc-machine-processor.h>.md before porting what uses it

**D409** (dependency <ogc/tpl.h>): Which crate replaces <ogc/tpl.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<ogc-tpl.h>.md before porting what uses it

**D410** (dependency <ostream>): Which crate replaces <ostream> (used by 1 unit)?

> Research it against primary sources into rust/research/<ostream>.md before porting what uses it

**D411** (dependency <pc.h>): Which crate replaces <pc.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<pc.h>.md before porting what uses it

**D412** (dependency <pixman.h>): Which crate replaces <pixman.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<pixman.h>.md before porting what uses it

**D413** (dependency <psp2/apputil.h>): Which crate replaces <psp2/apputil.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-apputil.h>.md before porting what uses it

**D414** (dependency <psp2/audioout.h>): Which crate replaces <psp2/audioout.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-audioout.h>.md before porting what uses it

**D415** (dependency <psp2/camera.h>): Which crate replaces <psp2/camera.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-camera.h>.md before porting what uses it

**D416** (dependency <psp2/gxm.h>): Which crate replaces <psp2/gxm.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-gxm.h>.md before porting what uses it

**D417** (dependency <psp2/ime_dialog.h>): Which crate replaces <psp2/ime_dialog.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-ime_dialog.h>.md before porting what uses it

**D418** (dependency <psp2/io/dirent.h>): Which crate replaces <psp2/io/dirent.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-io-dirent.h>.md before porting what uses it

**D419** (dependency <psp2/motion.h>): Which crate replaces <psp2/motion.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-motion.h>.md before porting what uses it

**D420** (dependency <psp2/photoexport.h>): Which crate replaces <psp2/photoexport.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-photoexport.h>.md before porting what uses it

**D421** (dependency <psp2/power.h>): Which crate replaces <psp2/power.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-power.h>.md before porting what uses it

**D422** (dependency <psp2/rtc.h>): Which crate replaces <psp2/rtc.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-rtc.h>.md before porting what uses it

**D423** (dependency <psp2/sysmodule.h>): Which crate replaces <psp2/sysmodule.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-sysmodule.h>.md before porting what uses it

**D424** (dependency <psp2/system_param.h>): Which crate replaces <psp2/system_param.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-system_param.h>.md before porting what uses it

**D425** (dependency <psp2/types.h>): Which crate replaces <psp2/types.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<psp2-types.h>.md before porting what uses it

**D426** (dependency <pthread_np.h>): Which crate replaces <pthread_np.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<pthread_np.h>.md before porting what uses it

**D427** (dependency <random>): Which crate replaces <random> (used by 1 unit)?

> Research it against primary sources into rust/research/<random>.md before porting what uses it

**D428** (dependency <regex>): Which crate replaces <regex> (used by 1 unit)?

> Research it against primary sources into rust/research/<regex>.md before porting what uses it

**D429** (dependency <riscv_vector.h>): Which crate replaces <riscv_vector.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<riscv_vector.h>.md before porting what uses it

**D430** (dependency <semaphore.h>): Which crate replaces <semaphore.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<semaphore.h>.md before porting what uses it

**D431** (dependency <shlobj.h>): Which crate replaces <shlobj.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<shlobj.h>.md before porting what uses it

**D432** (dependency <stdatomic.h>): Which crate replaces <stdatomic.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<stdatomic.h>.md before porting what uses it

**D433** (dependency <string>): Which crate replaces <string> (used by 1 unit)?

> Research it against primary sources into rust/research/<string>.md before porting what uses it

**D434** (dependency <strstream.h>): Which crate replaces <strstream.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<strstream.h>.md before porting what uses it

**D435** (dependency <switch/kernel/mutex.h>): Which crate replaces <switch/kernel/mutex.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<switch-kernel-mutex.h>.md before porting what uses it

**D436** (dependency <switch/kernel/thread.h>): Which crate replaces <switch/kernel/thread.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<switch-kernel-thread.h>.md before porting what uses it

**D437** (dependency <synchapi.h>): Which crate replaces <synchapi.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<synchapi.h>.md before porting what uses it

**D438** (dependency <sys/cygwin.h>): Which crate replaces <sys/cygwin.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<sys-cygwin.h>.md before porting what uses it

**D439** (dependency <sys/dcmd_blk.h>): Which crate replaces <sys/dcmd_blk.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<sys-dcmd_blk.h>.md before porting what uses it

**D440** (dependency <sys/file.h>): Which crate replaces <sys/file.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<sys-file.h>.md before porting what uses it

**D441** (dependency <sys/mount.h>): Which crate replaces <sys/mount.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<sys-mount.h>.md before porting what uses it

**D442** (dependency <sys/param.h>): Which crate replaces <sys/param.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<sys-param.h>.md before porting what uses it

**D443** (dependency <sys/statvfs.h>): Which crate replaces <sys/statvfs.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<sys-statvfs.h>.md before porting what uses it

**D444** (dependency <sys/sysctl.h>): Which crate replaces <sys/sysctl.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<sys-sysctl.h>.md before porting what uses it

**D445** (dependency <sys/uio.h>): Which crate replaces <sys/uio.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<sys-uio.h>.md before porting what uses it

**D446** (dependency <termio.h>): Which crate replaces <termio.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<termio.h>.md before porting what uses it

**D447** (dependency <tex3ds.h>): Which crate replaces <tex3ds.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<tex3ds.h>.md before porting what uses it

**D448** (dependency <type_traits>): Which crate replaces <type_traits> (used by 1 unit)?

> Research it against primary sources into rust/research/<type_traits>.md before porting what uses it

**D449** (dependency <unicode/ubrk.h>): Which crate replaces <unicode/ubrk.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<unicode-ubrk.h>.md before porting what uses it

**D450** (dependency <unicode/ucol.h>): Which crate replaces <unicode/ucol.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<unicode-ucol.h>.md before porting what uses it

**D451** (dependency <unicode/uregex.h>): Which crate replaces <unicode/uregex.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<unicode-uregex.h>.md before porting what uses it

**D452** (dependency <unicode/ustring.h>): Which crate replaces <unicode/ustring.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<unicode-ustring.h>.md before porting what uses it

**D453** (dependency <unicode/utf16.h>): Which crate replaces <unicode/utf16.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<unicode-utf16.h>.md before porting what uses it

**D454** (dependency <unicode/utypes.h>): Which crate replaces <unicode/utypes.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<unicode-utypes.h>.md before porting what uses it

**D455** (dependency <unixio.h>): Which crate replaces <unixio.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<unixio.h>.md before porting what uses it

**D456** (dependency <utility>): Which crate replaces <utility> (used by 1 unit)?

> Research it against primary sources into rust/research/<utility>.md before porting what uses it

**D457** (dependency <vecintrin.h>): Which crate replaces <vecintrin.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<vecintrin.h>.md before porting what uses it

**D458** (dependency <vector>): Which crate replaces <vector> (used by 1 unit)?

> Research it against primary sources into rust/research/<vector>.md before porting what uses it

**D459** (dependency <vxWorks.h>): Which crate replaces <vxWorks.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<vxWorks.h>.md before porting what uses it

**D460** (dependency <wiidrc/wiidrc.h>): Which crate replaces <wiidrc/wiidrc.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<wiidrc-wiidrc.h>.md before porting what uses it

**D461** (dependency <wiiuse/wpad.h>): Which crate replaces <wiiuse/wpad.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<wiiuse-wpad.h>.md before porting what uses it

**D462** (dependency <wmmintrin.h>): Which crate replaces <wmmintrin.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<wmmintrin.h>.md before porting what uses it

**D463** (dependency <zconf.h>): Which crate replaces <zconf.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<zconf.h>.md before porting what uses it

**D464** (dependency <zip.h>): Which crate replaces <zip.h> (used by 1 unit)?

> Research it against primary sources into rust/research/<zip.h>.md before porting what uses it

**D465** (dependency <libavcodec/avcodec.h>): <libavcodec/avcodec.h> maps to ffmpeg-next only in part (used by 2 units; Binds the same C libraries with a safe Rust API, so the libav* calls map to it closely. For pure Rust, remade-ffmpeg covers a subset of codecs, with its own API). Use it?

> Use ffmpeg-next, and record cases for the behavior it does not cover

**D466** (tangled units): src/platform/sdl/gl-common.c, src/platform/sdl/main.c import each other (418 lines). Port them as one piece?

> Yes: one piece in wave 2, no glue between its parts

**D467** (tangled units): src/third-party/zlib/inffast.c, src/third-party/zlib/inflate.c, src/third-party/zlib/inftrees.c import each other (1585 lines). Port them as one piece?

> Yes: one piece in wave 4, no glue between its parts

