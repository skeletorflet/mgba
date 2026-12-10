#!/bin/bash
# C compiler for rust-anything's C recorder, scoped to mGBA.
#
# rust-anything compiles every .c file it discovers into one shared library. mGBA's CMake
# selects sources per platform, so that flat list pulls in 3DS/PSP2/SDL sources and fails.
# This keeps only the unit under port and adds the core defines the mGBA build uses.
#
#   export MGBA_ROOT=/path/to/mgba
#   export MGBA_KEEP=src/util/hash.c     # the unit passed to `rust-anything bridge`
#   cp rust/tools/cc-mgba.sh ~/.local/bin/cc && chmod +x ~/.local/bin/cc
#
# Needs a clang-compatible cc. In WSL without gcc: zig cc.
set -euo pipefail

: "${MGBA_ROOT:?set MGBA_ROOT to the mGBA checkout}"
: "${MGBA_KEEP:?set MGBA_KEEP to the unit's path, e.g. src/util/hash.c}"

args=()
for arg in "$@"; do
	case "$arg" in
		*.c)
			[[ "$arg" == *"$MGBA_KEEP" ]] && args+=("$arg")
			;;
		*)
			args+=("$arg")
			;;
	esac
done

exec "${CC_REAL:-zig}" cc \
	-I"$MGBA_ROOT/include" \
	-DM_CORE_GBA \
	-DM_CORE_GB \
	-DUSE_DEBUGGERS \
	-D_GNU_SOURCE \
	"${args[@]}"
