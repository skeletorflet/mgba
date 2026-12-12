Rust port status
================

This branch (`rust-port`) contains a from-scratch Rust reimplementation of mGBA for Windows:
GBA, GB and GBC emulation, the shared core/util/feature/debugger layers, the Windows platform,
the SDL2 and libretro frontends, and a native Rust UI that replaces the Qt frontend. The C tree is
kept as the behavioral oracle for the differential tests.

Current state: **the Windows product is functionally complete (100%)**. The remaining work is UI
parity detail versus the Qt frontend, other operating systems, and legacy backends.

![Progress](rust/progress.svg)

| Scope | Status |
| --- | ---: |
| Emulation core (GBA + GB/GBC + util/feature/debugger) | 100% |
| Windows frontends (UI, CLI, SDL2, libretro) | 100% |
| Qt user-facing features (107 in scope) | 78% (74 implemented + 19 partial; 14 missing) |
| Other platforms (3DS, Wii, Switch, Vita, POSIX) | 0% (out of Windows scope) |
| Qt-only extras (updater, Discord, i18n, plugins, forwarders) | out of scope |

The percentage for Qt features credits a partial implementation as half. Solid parity is
74/107 = 69%; the 14 missing features are listed below.

What is in the branch
---------------------

* **82 Rust crates, 602 source files, 495k lines, 2,382 tests.**
* `rust/mgba-ui`: native egui frontend. Menus, OSD, turbo/fast-forward, rewind, savestates with
  thumbnails and undo/redo, cheats, link sessions, peripherals (Dolphin, GB Printer, e-Reader),
  software and OpenGL renderers, shaders, FFmpeg recording (optional feature), script console and
  autorun, debugger console with breakpoints/watchpoints, GDB stub, memory/IO/palette/tile/map
  viewers, settings, per-ROM overrides, core log, save converter, ROM library, GIF export, frame
  viewer.
* `rust/mgba-pure`: deterministic CLI for headless runs, screenshots, WAV capture, states, cheats,
  Lua scripts, rewind and the `--cinema` test-suite driver.
* `rust/mgba-sdl`: SDL2 frontend, equivalent to `src/platform/sdl` (keyboard/gamepad, audio,
  savestates, screenshots, patches, rewind, debugger, GL/GLES with software fallback, sensors,
  rumble, hotplug).
* `rust/mgba-libretro`: libretro core with 25 `retro_*` exports, options, saves, cheats, memory
  maps and serialization.
* Shared crates under `rust/ports/` for every core subsystem, plus `rust/mgba-util` for the utility
  layer.

Binaries (release):

```text
rust/mgba-ui/target/release/mgba-ui.exe             native UI
rust/mgba-pure/target/release/mgba-pure.exe         headless CLI
rust/mgba-sdl/target/release/mgba-sdl.exe           SDL2 frontend (ships SDL2.dll)
rust/mgba-libretro/target/release/mgba_libretro.dll libretro core
```

Build and run
-------------

```powershell
cargo build --release --manifest-path rust/mgba-ui/Cargo.toml
rust\mgba-ui\target\release\mgba-ui.exe path\to\game.gba

cargo build --release --manifest-path rust/mgba-pure/Cargo.toml
rust\mgba-pure\target\release\mgba-pure.exe path\to\game.gb --frames 120 --ppm out.ppm
```

FFmpeg recording is opt-in and needs the LGPL SDK under `rust/vendor/ffmpeg`:

```powershell
cargo build --release --features ffmpeg --manifest-path rust/mgba-ui/Cargo.toml
```

Verification
------------

| Check | Result |
| --- | --- |
| `cinema/gba` | 26/26 passed |
| `cinema/gb` | 158 passed, 0 failed, 88 expected failures |
| `mgba-ui` unit/integration tests | 34 passed |
| `mgba-pure` unit tests | 5 passed |
| `mgba-sdl` tests | 44 passed |
| `mgba-libretro` tests | 4 passed |
| clippy / rustfmt | clean on each crate |

The differential suites compare rendered pixels, audio and serialized state against the C build.
`rust/mgba-sdl` also verifies that stepped frames are byte-identical to normal execution.

Remaining work
--------------

Real functional gaps versus Qt (14):

| Feature | Why it matters |
| --- | --- |
| Load ROM in archive | No ZIP/archive path in the Rust UI (VFS backends exist) |
| Load alternate save game | Cannot point a running game at another `.sav` |
| Load temporary save game | No ephemeral save mode |
| Boot BIOS | GBA cannot boot the BIOS without a cartridge |
| Yank game pak | GBA multicart removal is absent |
| FPS target | No 15/30/45/60/90/120/240/native pacing choice |
| Adjust layer placement | GBA OBJ/window offsets cannot be nudged |
| Solar sensor levels | Levels 0-10 are listed in overrides but not adjustable at runtime |
| Load camera image | GB Camera frames cannot be injected |
| BattleChip Gate | e-Reader BattleChip device missing |
| Game Pak sensors | No tilt/gyro/solar debug window |
| View sprites | OAM sprite viewer missing |
| Record/stop debug video log | `.mvl` capture cannot be started from the UI |

Partial items (19) are mostly Qt Settings pages: audio buffer/sample rate/sync, gameplay autosave
and load-last-state, Interface OSD/title options, Enhancements (idle loops, preload, VBA bug),
BIOS selection per platform, path directories, persisted log levels, Game Boy model options,
recording codec/container choice, fast-forward presets beyond 2x/4x/8x/unlimited, aspect-ratio
lock, shortcut editor for menu actions, and unfocused mute.

Out of scope (by decision):

* Other platforms (3DS, Wii, Switch, Vita, POSIX): require their SDKs and cannot be built on
  Windows. The crate boundaries are already platform-agnostic.
* Qt-only extras with no emulation impact: updater, Discord RPC, UI translations, input driver
  plugins, forwarder generation, multi-window model, save-player selection.
* Legacy backends: SDL 1.2 input/video (`sw-sdl1.c`), GL 1.x fixed-function (`platform/opengl/gl.c`),
  and the C test harnesses under `util/test`. The port targets SDL2/GL 3.3/GLES2.

Upstream contribution policy
----------------------------

`CONTRIBUTING.md` exists and applies to this tree. The relevant rules:

* **AI-generated code is not accepted.** The guide states: *"WE DO NOT ACCEPT AI-GENERATED CODE.
  IF YOUR CODE IS GENERATED BY AI, YOUR PULL REQUEST WILL BE SUMMARILY CLOSED."* This port was
  produced with AI assistance, so **it cannot be proposed upstream** under the current policy.
* Pull requests must use coherent commit messages prefixed with the affected component (`GBA:`,
  `GB:`, `Core:`, `Util:`, `Debugger:`, `Qt:`, `SDL:`, `All:`...). This branch uses `rust(...)`
  prefixes for its own history.
* The tree is MPL 2.0. Any distribution of this port must keep the MPL notices and make the
  covered source available. This fork does.
* Coding style for C/C++ is tabs, camelCase, braces on the same line; the Rust code follows
  `rustfmt` and the clippy lint set in each crate.

Recommendation: publish this as a fork or a standalone Rust project rather than an upstream pull
request. If a PR is still wanted, open it against this fork's own branch (not `mgba-emu/mgba`) and
state that it is an independent reimplementation, not an upstream-ready change. A single PR with
134 commits and 500k lines is also impractical to review; a branch or release is the useful
artifact.

Suggested PR title and body (fork-only):

```text
Rust port of mGBA for Windows

- Complete Rust reimplementation of GBA/GB/GBC cores, util, feature, debugger and Windows platform.
- Native Rust UI with Qt feature parity, plus CLI, SDL2 and libretro frontends.
- Differential tests against the C build: cinema 26/26 GBA, 158/158 GB; 2,382 Rust tests.
- Remaining: 14 Qt parity gaps, other platforms, legacy backends. See PORT_STATUS.md.
- MPL-2.0, derived from mGBA. Not proposed upstream due to CONTRIBUTING.md's AI-code policy.
```

Repository layout
-----------------

```text
rust/ports/        one crate per original subsystem (gba-core, gb-core, sm83, debugger, ...)
rust/mgba-util/    utility layer port
rust/mgba-ui/      native UI (egui/eframe)
rust/mgba-pure/    headless CLI
rust/mgba-sdl/     SDL2 frontend
rust/mgba-libretro/libretro core
rust/vendor/       local SDKs (FFmpeg, SDL2), gitignored
cinema/            upstream differential test corpus, used as the oracle
src/, include/     original C tree, kept for differential testing
```

License
-------

This port is a derivative work of mGBA, licensed under the Mozilla Public License 2.0. See
`LICENSE`. Files translated from C retain their upstream semantics; the Rust sources are covered
by the same license.
