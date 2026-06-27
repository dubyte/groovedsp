#!/bin/bash
# Cross-compile Carla standalone for aarch64 (Raspberry Pi 5).
# Used by package_deb.sh to bundle Carla into the .deb.
#
# Prerequisites: gcc-aarch64-linux-gnu, cmake, git, make
#   sudo apt-get install -y gcc-aarch64-linux-gnu cmake git build-essential
#
# Output:
#   build_carla/lib/libcarla_standalone2.so       — shared library
#   build_carla/frontend/carla_backend.py          — Python module (+ deps)

set -e

ARCH=$(uname -m)
if [ "$ARCH" != "aarch64" ]; then
    echo "Skipping Carla cross-compilation on $ARCH host."
    echo "Carla standalone must be built natively on aarch64 (Raspberry Pi)."
    echo "The .deb will be built without bundled Carla — install Carla manually."
    mkdir -p "$(dirname "$0")/../build_carla/lib"
    mkdir -p "$(dirname "$0")/../build_carla/frontend"
    exit 0
fi

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" &> /dev/null && pwd)
CARLA_SRC_DIR="$SCRIPT_DIR/../build_carla/src"
CARLA_OUT_DIR="$SCRIPT_DIR/../build_carla"

# --- clone if needed ---
if [ ! -d "$CARLA_SRC_DIR" ]; then
    echo "Cloning Carla recursively into $CARLA_SRC_DIR ..."
    git clone --recursive --depth 1 https://github.com/falkTX/Carla.git "$CARLA_SRC_DIR"
fi

cd "$CARLA_SRC_DIR"

# --- cross-compile ---
echo "Cross-compiling Carla for aarch64..."
export CC=aarch64-linux-gnu-gcc
export CXX=aarch64-linux-gnu-g++
export AR=aarch64-linux-gnu-ar
export PKG_CONFIG_PATH=/usr/lib/aarch64-linux-gnu/pkgconfig
export CFLAGS="-O2"
export CXXFLAGS="-O2"

# Carla's Makefile uses `make features` then `make`
# Disable HYLIA (needs X11) and optional JACK tools to simplify cross-compilation.
make NOOPT=true HAVE_HYLIA=false -j"$(nproc)" || {
    echo "Carla build failed. Ensure cross-compilation toolchain is installed:"
    echo "  sudo apt-get install -y gcc-aarch64-linux-gnu g++-aarch64-linux-gnu"
    exit 1
}

# --- stage output ---
echo "Staging Carla artifacts to $CARLA_OUT_DIR ..."
mkdir -p "$CARLA_OUT_DIR/lib"
cp build/libcarla_standalone2.so "$CARLA_OUT_DIR/lib/" 2>/dev/null || {
    # Fallback: try source/build
    cp source/build/libcarla_standalone2.so "$CARLA_OUT_DIR/lib/" 2>/dev/null || {
        echo "ERROR: Cannot find libcarla_standalone2.so. Check Carla build output."
        exit 1
    }
}

mkdir -p "$CARLA_OUT_DIR/frontend"
cp -r source/frontend/* "$CARLA_OUT_DIR/frontend/"

echo "Carla cross-compilation complete."
echo "  Library : $CARLA_OUT_DIR/lib/libcarla_standalone2.so"
echo "  Frontend: $CARLA_OUT_DIR/frontend/carla_backend.py"
