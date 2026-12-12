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
  Save/Load state slots (Shift+F1–F9 / F1–F9), Rewind (Ctrl+Z/backquote),
  Rewind depth, Record video (ffmpeg feature), Mute/Volume.
- **View**: integer scale, SGB border.
- **Tools**: Debugger (F11), Cheats, Input remapping, Link session,
  Dolphin, Scan e-Reader dotcodes.
- **Help**: About.

Keys: X/Z = A/B, A/S = L/R, Enter/Backspace = Start/Select, arrows = d-pad.
Player 2 in a link session: U/O = A/B, Y = Select, P = Start, I/J/K/L = d-pad.
F12 writes a PNG screenshot next to the ROM.

Saves (`<rom>.sav`, GB MBC3 RTC suffix) and settings
(`%APPDATA%\mgba-ui\mgba-ui.ini`) are written automatically. `MGBA_UI_CONFIG_DIR`
overrides the settings directory.

`--smoke N` runs headlessly and verifies frames, state slots, cheats, audio
(dry run), saves, settings, PNG screenshots, rewind determinism, recording
decode, debugger operations, BIOS/patch/RTC/remap, Dolphin/GBP/printer hosts and
e-Reader scanning.

## Not covered

GPU shaders, OSD/screenshot preview dialogs, save-state thumbnails, and full
Qt menu/dialog parity.
