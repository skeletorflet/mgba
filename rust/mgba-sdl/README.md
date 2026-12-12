# mgba-sdl

SDL2 frontend for the pure-Rust mGBA ports, ported from `src/platform/sdl` (`main.c`,
`sdl-events.c`, `sdl-audio.c`, `sw-sdl2.c`, `sdl-common.h`).

It drives the ported cores (`gba-core`, `gb-core`) and their software renderers. No C mGBA or C
frontend code is linked; SDL2 is the only external library.

## Build

The SDL2 2.32.10 development kit is expected under `rust/vendor/sdl2/SDL2-2.32.10`
(gitignored). `build.rs` adds `<kit>/lib/x64` to the native link search path and copies
`SDL2.dll` into `target/<profile>` and `target/<profile>/deps`, so the binary and the test
executables find it next to themselves on Windows.

```text
cd rust/mgba-sdl
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
```

## Usage

```text
mgba-sdl [options] ROM
```

Standard `mArguments` options are the ported ones (`feature-cli`): `-b/--bios FILE`,
`-c/--cheats FILE`, `-C/--config OPTION=VALUE`, `-t/--savestate FILE`, `-p/--patch FILE`
(accepted; patch application is not ported), `-s/--frameskip N`, `-l/--log-level N`,
`--version`, `-h/--help`, `-1`…`-8`/`--scale X` and `-f/--fullscreen`.

Frontend additions:

| Option | Meaning |
| --- | --- |
| `--frames N` | Run exactly `N` frames, then write the requested outputs and exit 0. Frame pacing is disabled, so the run is deterministic. |
| `--screenshot PATH` | Write the final visible frame as a PNG (RGB565-quantised, matching the cinema recorder). |
| `--save-state PATH` | Write a savestate when the run ends. |
| `--cheat CODE` | Add one cheat code (repeatable); `-c FILE` reads one code per line, `#` comments ignored. |

Savestates, screenshots and cheats use the ported serializers, `gba-cheats`/`gb-peripherals` and
`util-image` PNG writer.

## Input

Keyboard (from `mSDLInitBindingsGBA`, applied to GB and GBA):

| Game Boy Advance | Key |
| --- | --- |
| A / B | X / Z |
| L / R | A / S |
| Start / Select | Return / Backspace |
| D-pad | Arrow keys |

Controller: A/B, shoulder buttons for L/R, Start/Back, D-pad; left stick maps to the D-pad with
the same ±0x4000 dead zone as `sdl-events.c`.

| Hotkey | Action |
| --- | --- |
| Ctrl+F | Toggle fullscreen |
| Ctrl+P | Toggle pause |
| Ctrl+N | Advance one frame while paused |
| Ctrl+R | Reset |
| Backslash | Pause after the current frame |
| F1–F9 / Shift+F1–F9 | Load / save slot `<ROM>.ssN` |
| F12 | PNG screenshot next to the ROM |
| Tab (hold) | Mute audio while held (`sync.audioWait`) |
| M | Toggle mute |
| `=`/`+`, `-`, `0` | Speed multiplier up/down/reset (fast-forward) |

## Video and audio

The software renderer's `0x00BBGGRR` words are converted once per frame into a streaming RGB565
texture sized for the machine's maximum frame (240x160 GBA, 256x224 GB with SGB border). The
visible rectangle is copied through a logical-size renderer, which keeps the aspect ratio and
enables integer scaling. Pause draws two bars over the last frame without involving the core.

Audio is queued with `SDL_QueueAudio` at the core sample rate (32768 Hz GBA, 131072 Hz GB). If the
device rejects that rate the device is reopened at 48 kHz and the samples are linearly resampled;
this is the only rate conversion. Mute/`Tab` zero the queued block immediately. When the core runs
faster than the device (speed-up), audio is dropped once the queue exceeds one second instead of
growing without bound.

## Deterministic headless tests

`tests/cinema.rs` runs the binary with `SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy` and
`--frames N --screenshot`, then compares the PNG with the C-recorded cinema baseline after
RGB565 quantisation (0 differing pixels):

* `cinema/gb/acid/dmg-acid2/test.gb`: `skip=15`, so `--frames 16` matches `baseline_0000.png`.
* `cinema/gba/blend/disabled-bg-semitrans-blend/test.gba`: `skip=10`, so `--frames 11` matches.

## C coverage and gaps

Covered by this port: `main.c`'s argument/usage flow, core selection and reset, savestate load and
the run loop; `sw-sdl2.c`'s window, streaming texture and `RenderCopy` loop; `sdl-audio.c`'s
device setup, resampling and high-water behavior (as a queue); `sdl-events.c`'s SDL2 keyboard and
controller branches, quit/resize handling, pause/step/reset/fullscreen/state keys and screenshot.

Not covered:

* **`sw-sdl1.c` is SDL 1.2-only and is not part of the SDL2 path.** `src/platform/sdl/CMakeLists.txt`
  selects it only when `SDL_VERSION VERSION_LESS "2"` (line 109–113), and the file uses
  SDL 1.2 APIs (`SDL_SetVideoMode`, `SDL_Surface`/`SDL_LockSurface`, `SDL_Flip`,
  `SDL_WM_SetCaption`). This frontend links SDL 2.32.10 (the same path that selects `sw-sdl2.c`),
  so the 1.2 code has no equivalent branch here.
* OpenGL/GLES renderers (`gl-sdl.c`, `gles2-sdl.c`, `gl-common.c`): the port always uses the
  software renderer.
* `sdl-events.c`'s debugger (F11), rewind (backquote) and gyro/tilt/rumble plumbing; the frontend
  is single-player and has no debugger or motion sensors.
* Joystick hotplug (`mSDLUpdateJoysticks`): controllers are enumerated once at startup. A
  controller plugged in later is not attached to the player.
* `mArgumentsApplyFileLoads`: `-p/--patch` is accepted by the parser but not applied.
* `sdl-events.c`'s gamepad naming helpers (`mSDLButtonName`/`mSDLAxisName`) are UI-only and not
  needed by this frontend.
