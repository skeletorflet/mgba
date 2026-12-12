# mgba-pure

Pure-Rust runner for the ported mGBA cores. It loads GB/GBC/GBA ROMs and drives the
Rust emulation crates under `rust/ports/`; it does not link `mgba.lib` or the C core.

## Build

```sh
cargo build --release --manifest-path rust/mgba-pure/Cargo.toml
```

The binary is `rust/mgba-pure/target/release/mgba-pure.exe`.

## Usage

```sh
mgba-pure <rom> [options]
```

| Option | Effect |
| --- | --- |
| `--frames N` | Run N frames after any script. |
| `--hash` | Print an FNV hash per frame and a summary. |
| `--frameskip N` | Render one frame out of N+1 (`opts.frameskip`; negative is automatic). |
| `--ppm PATH` | Write the final frame as binary PPM (160x144, 240x160, or 256x224 with `--sgb-border`). |
| `--wav PATH` | Write the run's audio as 16-bit stereo PCM WAV at the core's native rate. |
| `--window` | Open a live window at native size, ~60 fps, with keyboard and gamepad input. |
| `--scale N` | Integer window scale. |
| `--window-dry-run` | Exercise presentation headlessly. |
| `--audio` | Play audio through the default output device (windowed mode). |
| `--gamepad` / `--no-gamepad` | Enable or disable the first connected gamepad (enabled by default in a window). |
| `--audio-dry-run` | Exercise resampling/consumption headlessly. |
| `--save-state PATH` / `--load-state PATH` | Save or load a core state. |
| `--rewind` / `--rewind-max N` / `--rewind-to F` | Enable rewind history, bound it, or rewind to frame F (headless). Backspace rewinds in a window. |
| `--cheat CODE` / `--cheat-file PATH` | Apply GameShark/CodeBreaker/Game Genie/VBA codes. |
| `--script PATH` | Run a Lua script against the emulator (`emu:read8`, `write8`, `frameAdvance`, ...). |
| `--model dmg\|mgb\|sgb\|cgb\|agb` | Force the GB model at reset. |
| `--sgb-border` | Present the full 256x224 SGB buffer instead of the 160x144 crop. |
| `--cinema DIR` | Discover and run the cinema tests under `DIR`, comparing every frame to its PNG baselines. |

## Cinema tests

```sh
mgba-pure --cinema cinema/gb/acid
mgba-pure --cinema cinema/gb/blargg
mgba-pure --cinema cinema/gba
```

The runner mirrors `src/platform/test/cinema-main.c`: it merges `config.ini` from `DIR` down to
each test directory, runs `skip` frames, then compares `frames` frames (default 3600) against
`baseline_NNNN.png`. `[testinfo]` supplies `skip`, `frames`, `fail`, `ignore` and the
`frame:mask,...` input schedule (GBA key bits, also used by the Game Boy core). `[ports.cinema]`
supplies core options, notably `gb.model` and `sgb.borders`.

Each test prints `pass`, `fail`, `xfail`, `xpass`, `error` or `skip`, followed by counts when
frames differ, and the run ends with a totals line. `fail=1` tests compare `xbaseline_NNNN.png`
when the primary baseline differs: a matching or missing xbaseline is `xfail` (success), while a
differing xbaseline is a real `fail`. `fail` and `error` exit nonzero; `xfail`, `xpass` and
`skip` do not. GBA `test.mvl` video logs are replayed through `feature-video-log` and the
embedded savestate seeds the software renderer; a log ends at its footer, so the number of
compared frames is the number of frames the recording holds. Game Boy video logs are still
reported as skipped.

## Verification

- GB/GBC and GBA software rendering reproduce the `cinema/` baselines pixel-exactly
  (0 differing pixels on the tested ROMs).
- `--save-state`/`--load-state` and rewound states are byte-identical to a direct run.
- Cheats and Lua scripts observably change the frame hash/pixels.
- Each ported crate has differential tests against its C original; `cargo clippy -D warnings`
  is clean across the workspace.

## Limitations

- The frontend is a compact minifb/CPAL one; the original Qt/SDL/libretro frontends are not ported.
- Lua exposes the scripting.c API subset documented in `rust/ports/scripting`.
- GBA `SystemHost.cpu` still holds a placeholder `arm_core::Arm`; execution goes through
  `BusMemory`, and the live CPU frame is transferred around each step.
- Some SGB presentation policy and peripheral hooks (tilt, rumble, camera) are not wired into the CLI.
