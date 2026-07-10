#!/bin/bash
# Professional Development Sync Script for Groove DSP
# Automatically syncs local changes to the Raspberry Pi and prepares it for live testing.

set -e

if [ "$#" -ne 1 ]; then
    echo "Usage: ./dev-sync.sh <pi-username@pi-ip-address>"
    echo "Example: ./dev-sync.sh dubyte@192.168.1.100"
    exit 1
fi

PI_TARGET=$1
DEV_DIR="~/groovedsp-dev"

echo "==========================================="
echo "   Groove DSP - Development Sync & Deploy   "
echo "==========================================="

echo "[1/4] Syncing local codebase to $PI_TARGET..."
# Exclude git, build artifacts, and virtual environments to ensure a fast, clean sync
rsync -avz --exclude '.git' --exclude 'plugins/svnr/target' --exclude 'venv' --exclude 'groovedsp-venv' --exclude '.ruff_cache' --exclude '__pycache__' ./ "$PI_TARGET:$DEV_DIR/"

echo "[2/4] Stopping production services on the Pi..."
ssh "$PI_TARGET" "sudo systemctl stop groovedsp groovedsp-web || true"

echo "[3/4] Compiling Rust plugin natively on the Pi..."
ssh "$PI_TARGET" "
    if ! command -v cargo &> /dev/null; then
        echo 'Error: Cargo (Rust) is not installed on the Pi.'
        echo 'Please run this on the Pi to install it: curl --proto \'=https\' --tlsv1.2 -sSf https://sh.rustup.rs | sh'
        exit 1
    fi
    cd $DEV_DIR/plugins/svnr && cargo build --release && mkdir -p ~/.ladspa && cp target/release/libsvnr.so ~/.ladspa/svnr.so
"

echo "[4/4] Setting up Python environment..."
ssh "$PI_TARGET" "cd $DEV_DIR && python3 -m venv venv && source venv/bin/activate && pip install -r requirements.txt"

echo "==========================================="
echo " Deploy Complete! "
echo ""
echo " To test your code, SSH into the Pi and run:"
echo "   cd groovedsp-dev"
echo "   source venv/bin/activate"
echo "   ./run.sh"
echo "==========================================="
