# mgba-ui

Desktop frontend for the pure-Rust mGBA cores, built with `eframe`/`egui`.

## Build

```sh
cargo build --release --manifest-path rust/mgba-ui/Cargo.toml
```

Video recording needs the vendored FFmpeg SDK:

```sh
cargo build --release --features ffmpeg --manifest-path rust/mgba-ui/Cargo.toml
```

Set `FFMPEG_DIR` (already in `.cargo/config.toml`) and put
`rust/vendor/ffmpeg/bin` on `PATH` at runtime.

## Usage

```sh
mgba-ui [rom] [--scale N] [--cheat CODE] [--script PATH] [--model ...]
        [--sgb-border] [--smoke N]
```

- **File**: Open ROM, Open ROM with Patch (IPS/UPS), Select BIOS, Quit.
- **Emulation**: Pause/Resume (Ctrl+P), Reset (Ctrl+R), Frame advance (Ctrl+N),
  Fast-forward (hold Tab; Ctrl+Tab latches it; speed 2x/4x/8x/unlimited in the
  menu, audio muted while fast-forwarding),
  Save state… / Load state… slot browsers with PNG thumbnails, timestamps and
  delete/overwrite confirmation (Shift+F1–F9 / F1–F9 still save/load slots 1–9),
  Rewind (Ctrl+Z/backquote), Rewind depth, Record video (ffmpeg feature),
  Mute/Volume.
- **View**: integer scale, SGB border, Shader (None, Scanlines, LCD grid, CRT,
  Sharp bilinear on the CPU; GPU: None, Scanlines, LCD grid, CRT through GLSL)
  with an intensity slider. A GPU mode that cannot compile falls back to its CPU
  counterpart and reports the driver error.
- **Video**: GBA renderer (Software or OpenGL). OpenGL runs the ported
  `gba/renderers/gl.c` pipeline on eframe's context and copies the finished
  RGBA framebuffer back for the existing CPU/GLSL presentation; Game Boy and
  Game Boy Color always use the software renderer. The choice is persisted as
  `gbaRenderer` in the settings file, and a missing context or shader
  compile/link failure falls back to software with an OSD warning.
- **Tools**: Debugger (F11), Cheats, Input remapping, Link session,
  Dolphin, Scan e-Reader dotcodes.
- **Help**: About.

Keys: X/Z = A/B, A/S = L/R, Enter/Backspace = Start/Select, arrows = d-pad.
Player 2 in a link session: U/O = A/B, Y = Select, P = Start, I/J/K/L = d-pad.
F12 writes a PNG screenshot next to the ROM and opens the preview window with
Save as…. Pause, state, screenshot, rewind, recording, cheat and error
messages appear as a transient on-screen OSD stack over the framebuffer.

Saves (`<rom>.sav`, GB MBC3 RTC suffix) and settings
(`%APPDATA%\mgba-ui\mgba-ui.ini`) are written automatically. `MGBA_UI_CONFIG_DIR`
overrides the settings directory. Save states write `<rom>.ssN`, a
`<rom>.ssN.png` thumbnail and a `<rom>.ssN.meta` timestamp/platform/size sidecar;
slots whose thumbnail or sidecar is missing or corrupt still appear in the
browser and can be loaded or deleted.

`--smoke N` runs headlessly and verifies frames, state slots and their thumbnail
pixels/metadata round trip, cheats, audio (dry run), saves, settings, PNG
screenshots and their preview decode, CPU shader identity/determinism and
per-frame cost, the GPU modes' CPU fallback, OSD add/expire behaviour, rewind
determinism, recording decode, debugger operations, BIOS/patch/RTC/remap,
Dolphin/GBP/printer hosts and e-Reader scanning.

## Not covered

Full Qt menu/dialog parity remains out of scope. The ShaderGen preset pipeline
is not imported; `View > Shader` offers fixed GLSL and CPU presets instead.
