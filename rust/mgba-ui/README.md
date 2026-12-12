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

 - **File**: Open ROM, Open ROM with Patch (IPS/UPS), ROM library (SQLite
  catalogue under the config directory; recursive `.gba`/`.gb`/`.gbc` scan with
  title, code, platform, size, CRC32 and mtime, list/grid views, search and
  platform filters, missing-file detection, launch, remove, rescan), Recent
  ROMs (persisted MRU of 10, clear), ROM info
  (title/code/maker/version/size/CRC32/MD5/SHA1/save path), Replace ROM,
  Save/Load state file to any path, Quick save/quick load of the most recently
  used state slot, Load save game… (installs a `.sav` into the running game with
  no reset and makes it the write target), Temporary save game (the medium stays
  in memory; no `.sav` reads or writes until cleared), Shutdown (unload the
  core), per-platform Game Boy/GBA BIOS selection, Quit. ROMs open straight from
  `.zip` archives (largest `.gba`/`.gb`/`.gbc` entry, else the largest entry) and
  `.lzma` streams; archive errors are reported in the error window.
- **Emulation**: Pause/Resume (Ctrl+P), Reset (Ctrl+R), Frame advance (Ctrl+N),
  FPS target (native 59.7275 Hz or 15/30/45/60/90/120/240 Hz, also driving
  fast-forward multiples), Fast-forward (hold Tab; Ctrl+Tab latches it; speed
  2x/4x/8x/16x/32x/64x/unlimited and Increase/Decrease speed actions in the
  menu, audio muted while fast-forwarding),
  GameShark button (held with Ctrl+G or latched in the menu; Game Boy Advance
  cheats only), Save state… / Load state… slot browsers with PNG thumbnails,
  timestamps and delete/overwrite confirmation (Shift+F1–F9 / F1–F9 still
  save/load slots 1–9), Rewind (hold Ctrl+Z for continuous rewinding),
  Rewind depth, autosave interval, load-last-state on install, Record video
  (ffmpeg feature; container/codec selectable in Settings), Mute/Volume.
 - **View**: integer scale, aspect-ratio lock, SGB border, bilinear filtering,
  interframe blending, hide menu bar (Ctrl+M; Esc leaves fullscreen and restores
  it), Shader (None,
  Scanlines, LCD grid, CRT, Sharp bilinear on the CPU; GPU: None, Scanlines,
  LCD grid, CRT through GLSL) with an intensity slider. A GPU mode that cannot
  compile falls back to its CPU counterpart and reports the driver error.
  Interface > Pause on focus loss / minimize pauses the machine when the window
  is unfocused or minimized; mute-while-unfocused, OSD-message and window-title
  toggles live there too.
- **Video**: GBA renderer (Software or OpenGL). OpenGL runs the ported
  `gba/renderers/gl.c` pipeline on eframe's context and copies the finished
  RGBA framebuffer back for the existing CPU/GLSL presentation; Game Boy and
  Game Boy Color always use the software renderer. The choice is persisted as
  `gbaRenderer` in the settings file, and a missing context or shader
  compile/link failure falls back to software with an OSD warning. Video layers
  toggles are listed from the core (`list_video_layers`) and persisted per
  platform.
 - **Audio**: per-channel toggles from the core (`list_audio_channels`), persisted
  per platform, plus Mute, volume, queue length (8–500 ms), requested sample
  rate, audio/video sync and fast-forward/unfocused muting.
- **Tools**: Undo/Redo state (in-memory history of the last N state actions,
  depth 1–32, configurable in the menu; Ctrl+Alt+Z/Ctrl+Alt+Y), Debugger (F11),
  Cheats, Input remapping, Shortcuts… (rebind every menu action with conflict
  detection; stored as `shortcut.<action>` in the settings file), Link session,
  Dolphin, Scan e-Reader dotcodes, Convert e-Reader card image to raw blocks,
  Apply patch to the running game,
  Game Boy Printer preview of the last print with Save as…, Frame viewer (last
  600 frames of wall time and emulated cycles, min/avg/max FPS, over-budget
  count, pause/clear), ROM library, and GIF export (scale 1–4, 5–30 fps, no
  dithering, output path picker, live frame counter).
- **Help**: About.

Keys: X/Z = A/B, A/S = L/R, Enter/Backspace = Start/Select, arrows = d-pad.
Player 2 in a link session: U/O = A/B, Y = Select, P = Start, I/J/K/L = d-pad.
F12 writes a PNG screenshot next to the ROM and opens the preview window with
Save as…. Pause, state, screenshot, rewind, recording, cheat and error
messages appear as a transient on-screen OSD stack over the framebuffer.
Settings cover per-platform BIOS files, save/state/screenshot/patch directories,
idle-loop and VBA-bug overrides, ROM preload (stored only; the ported cores
expose no API), GB model selection including SGB2/SCGB, core-log level and log
file, and the recording container/codec.

Saves (`<rom>.sav`, GB MBC3 RTC suffix) and settings
(`%APPDATA%\mgba-ui\mgba-ui.ini`) are written automatically. `MGBA_UI_CONFIG_DIR`
overrides the settings directory; the ROM library database is
`library.sqlite3` beside the settings file. Save states write `<rom>.ssN`, a
`<rom>.ssN.png` thumbnail and a `<rom>.ssN.meta` timestamp/platform/size sidecar;
slots whose thumbnail or sidecar is missing or corrupt still appear in the
browser and can be loaded or deleted.

`--smoke N` runs headlessly and verifies frames, archive loading (ZIP entry
selection and `.lzma`), alternate/temporary save modes, FPS targets, shortcut
rebinding, state slots and their thumbnail
pixels/metadata round trip, cheats, audio (dry run), saves, settings (including
the recent-ROM MRU), ROM info checksums, video layer/audio channel toggles, PNG
screenshots and their preview decode, CPU shader identity/determinism and
per-frame cost, the GPU modes' CPU fallback, OSD add/expire behaviour, rewind
determinism, recording decode, debugger operations, BIOS/patch/RTC/remap,
Dolphin/GBP/printer hosts and e-Reader scanning plus raw export, the ROM
library scan/dedupe/query/missing path, GIF header/frame decode, frame-history
statistics, state undo/redo, and memory next/previous match.

## Not covered

The ShaderGen preset pipeline is not imported; `View > Shader` offers fixed
GLSL and CPU presets instead. Layer placement and screen-region adjustment are
not ported.
