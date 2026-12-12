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
(IPS/UPS/BPS through the ported `patch` crate, applied before the core starts), `-d/--debug`
(command-line debugger), `-s/--frameskip N`, `-l/--log-level N`,
`--version`, `-h/--help`, `-1`…`-8`/`--scale X` and `-f/--fullscreen`.

Frontend additions:

| Option | Meaning |
| --- | --- |
| `--frames N` | Run exactly `N` frames, then write the requested outputs and exit 0. Frame pacing is disabled, so the run is deterministic. |
| `--rewind N` | After `--frames`, hold the rewind key for `N` frames (test seam for the backquote path). |
| `--gl` | Select the OpenGL renderer for the GBA when SDL can create a context; fall back to software otherwise. |
| `--gles` | With `--gl`, explicitly request an OpenGL ES 2 context profile (`SDL_GL_CONTEXT_PROFILE_ES`); implies `--gl`. The environment variable `MGBA_SDL_GLES=1` does the same. A driver without ES support falls back to software. |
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
the same ±0x4000 dead zone as `sdl-events.c`. Controllers are opened at startup and on
`SDL_CONTROLLERDEVICEADDED`; removal drops them (`SDL_CONTROLLERDEVICEREMOVED`).

Tilt/gyro: `mPERIPH_ROTATION` is fed from the first controller's accel/gyro sensors when it has
them, otherwise from raw joystick axes, with the `_mSDLRotationSample` math. The axis bindings
come from `mSDLJoystickLoad`: for the first controller's GUID, the `-C` override
`gba.input-profile.<GUID>.tiltAxisX`, `.tiltAxisY`, `.gyroAxisX`, `.gyroAxisY`, `.gyroAxisZ`
and `.gyroSensitivity`; unset keys fall back to the same names under `gba.input.SDLB`, and then
to `_mSDLAttachPlayer`'s defaults (tilt 2/3, gyro angle 0/1, no rate axis, sensitivity
`2.2e9`). Axis values accept decimal, `0x` hex and leading-zero octal, and are ignored unless
`0 <= axis < SDL_JoystickNumAxes`. Rumble: `mPERIPH_RUMBLE` drives the first controller through
the ported
`RumbleIntegrator` (level threshold `1/128`, 67 ms). Game Boy rumble uses the same sink through
`gb_machine::Rumble`.

| Hotkey | Action |
| --- | --- |
| Ctrl+F | Toggle fullscreen |
| Ctrl+P | Toggle pause |
| Ctrl+N | Advance one frame while paused |
| Ctrl+R | Reset |
| Backquote (hold) | Rewind through the rewind buffer (`rewindEnable`, 600 frames, interval 1 by default) |
| F11 | Enter the command-line debugger (also `-d` at startup) |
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

With `--gl`, a GBA machine uses the ported GL renderer (`gba-gl-renderer`) on an SDL OpenGL
window; the final composite texture is blitted directly with a one-quad shader and
`SDL_GL_SwapWindow`, so presentation matches `gl-sdl.c`. Game Boy always stays on the software
renderer, as in C. When the context or a shader cannot be created the frontend falls back to the
software window and reports why on stderr.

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

`tests/frontend.rs` covers an explicit `-p` (patched CRC and changed frame), a sibling `.ips`
patch autoloading and an explicit `-p` replacing it, `--rewind 3` after 11 frames (identical to
`--frames 9`), `-d` with piped `status`/`next`/`break`/`watch-range`/`trace`/`quit`, `--gles`
falling back to software under the dummy driver, and `--gl` against the software frame (skipped
when no GL context exists). `tests/peripherals.rs` attaches SDL's virtual game controller and
drives the hotplug handlers. The debugger's breakpoint, watchpoint and trace paths are also
unit-tested in `src/debugger.rs` against a synthetic ROM.

## C coverage and gaps

Covered by this port: `main.c`'s argument/usage flow, core selection and reset, savestate load and
the run loop; `sw-sdl2.c`'s window, streaming texture and `RenderCopy` loop; `sdl-audio.c`'s
device setup, resampling and high-water behavior (as a queue); `sdl-events.c`'s SDL2 keyboard and
controller branches, quit/resize handling, pause/step/reset/fullscreen/state keys and screenshot.

Notes and remaining gaps:

* **`sw-sdl1.c` is SDL 1.2-only and is not part of the SDL2 path.** `src/platform/sdl/CMakeLists.txt`
  selects it only when `SDL_VERSION VERSION_LESS "2"` (line 109–113), and the file uses
  SDL 1.2 APIs (`SDL_SetVideoMode`, `SDL_Surface`/`SDL_LockSurface`, `SDL_Flip`,
  `SDL_WM_SetCaption`). This frontend links SDL 2.32.10 (the same path that selects `sw-sdl2.c`),
  so the 1.2 code has no equivalent branch here.
* **GLES2** (`gles2-sdl.c`) uses the same ported renderer: `--gles` requests SDL's ES 2 context
  profile, `gba-gl-renderer` detects `OpenGL ES` from `GL_VERSION` and selects its ES shaders,
  and a driver without ES support falls back to software with the reason on stderr.
* The CLI debugger's breakpoints, watchpoints and tracing are enforced by the frontend, not by
  core hooks (the ported cores expose stepping and raw memory only): while a point or trace is
  active the run loop steps one instruction at a time, compares the program counter and diffs
  the watched bytes, like `mgba-ui`'s debugger. Consequences: read watchpoints are listed but
  never fire, write/change watchpoints detect a changed byte rather than an access (a write that
  preserves the value does not fire), and breakpoint/watchpoint condition expressions are
  accepted but not evaluated. `next`, `step`, `reset`, `status`, `disassemble`, `trace`, `break`,
  `watch`, `watch-range`, `enable`, `disable`, `delete`, `list`, memory and register commands
  work.
* `sdl-events.c`'s gamepad naming helpers (`mSDLButtonName`/`mSDLAxisName`) are UI-only and not
  needed by this frontend.
