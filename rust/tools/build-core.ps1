# Builds the mGBA C core as a static library for the Rust frontend (Windows x64).
#
# Produces mgba/build-win/Release/mgba.lib with GBA + GB + GBC and no frontends.
$ErrorActionPreference = "Stop"

$root = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$build = Join-Path $root "build-win"

$cmake = Get-Command cmake -ErrorAction SilentlyContinue
if ($cmake) {
    $cmakeExe = $cmake.Source
} else {
    $candidates = Get-ChildItem (Join-Path $root "..\tools") -Filter "cmake.exe" -Recurse -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "bin\\cmake\.exe$" }
    if (-not $candidates) {
        throw "cmake not found: install CMake or put it on PATH"
    }
    $cmakeExe = $candidates[0].FullName
}

$options = @(
    "-S", $root, "-B", $build,
    "-G", "Visual Studio 17 2022", "-A", "x64",
    "-DBUILD_STATIC=ON", "-DBUILD_SHARED=OFF",
    "-DBUILD_QT=OFF", "-DBUILD_SDL=OFF", "-DBUILD_HEADLESS=OFF",
    "-DBUILD_SUITE=OFF", "-DBUILD_TEST=OFF", "-DBUILD_EXAMPLE=OFF",
    "-DBUILD_LIBRETRO=OFF", "-DBUILD_PYTHON=OFF",
    "-DBUILD_GL=OFF", "-DBUILD_GLES2=OFF", "-DBUILD_GLES3=OFF",
    "-DUSE_EPOXY=OFF", "-DDISABLE_DEPS=ON",
    "-DUSE_ZLIB=OFF", "-DUSE_PNG=OFF", "-DUSE_LIBZIP=OFF", "-DUSE_SQLITE3=OFF",
    "-DUSE_ELF=OFF", "-DUSE_LZMA=OFF", "-DUSE_DISCORD_RPC=OFF",
    "-DUSE_JSON_C=OFF", "-DUSE_FREETYPE=OFF", "-DUSE_LUA=OFF",
    "-DENABLE_SCRIPTING=OFF", "-DLIBMGBA_ONLY=ON", "-DUSE_RUST_HASH=ON", "-DUSE_RUST_CRC32=ON"
)

& $cmakeExe @options
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& $cmakeExe --build $build --config Release --target mgba
exit $LASTEXITCODE
