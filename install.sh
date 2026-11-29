#!/bin/bash
# GrooveDSP - Automated Raspberry Pi Appliance Installer (Bookworm & Trixie arm64)
# Run via: curl -sSL https://raw.githubusercontent.com/dubyte/groovedsp/main/install.sh | sudo bash
set -e

if [ "$EUID" -ne 0 ]; then
    echo "Please run as root (or use: sudo bash)"
    exit 1
fi

echo "==========================================="
echo "   Groove DSP - Automated Installer"
echo "==========================================="

echo "[0/5] Checking for HiFiBerry HAT..."
if ! aplay -l 2>/dev/null | grep -q "hifiberry\|sndrpihifiberry"; then
    echo ""
    echo "⚠️  HiFiBerry DAC2 ADC Pro not detected yet. The boot overlay will"
    echo "    be configured now; audio starts after reboot with the HAT attached."
    echo ""
fi

echo "[1/5] Installing system & audio dependencies..."
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y \
    wget curl jq git build-essential pkg-config \
    jackd2 libjack-jackd2-0 libjack-jackd2-dev liblo-dev libasound2-dev libsndfile1 \
    alsa-utils python3 python3-pip python3-venv python3-dev

echo "[2/5] Configuring Raspberry Pi Boot Overlay..."
CONFIG_FILE="/boot/firmware/config.txt"
[ ! -f "$CONFIG_FILE" ] && [ -f "/boot/config.txt" ] && CONFIG_FILE="/boot/config.txt"

if [ -f "$CONFIG_FILE" ] && ! grep -q "^dtoverlay=hifiberry-dacplusadcpro" "$CONFIG_FILE"; then
    sed -i 's/^dtparam=audio=on/dtparam=audio=off/' "$CONFIG_FILE"
    sed -i 's/^dtoverlay=vc4-kms-v3d$/dtoverlay=vc4-kms-v3d,noaudio/' "$CONFIG_FILE"
    {
        echo ""
        echo "# Groove DSP HiFiBerry DAC2 ADC Pro Configuration"
        grep -q "^dtparam=audio=off" "$CONFIG_FILE" || echo "dtparam=audio=off"
        grep -q "^dtoverlay=vc4-kms-v3d,noaudio" "$CONFIG_FILE" || echo "dtoverlay=vc4-kms-v3d,noaudio"
        grep -q "^force_eeprom_read=0" "$CONFIG_FILE" || echo "force_eeprom_read=0"
        echo "dtoverlay=hifiberry-dacplusadcpro"
    } >> "$CONFIG_FILE"
    echo "Configured HiFiBerry overlay in $CONFIG_FILE"
else
    echo "Boot config already configured for HiFiBerry."
fi

echo "[3/5] Downloading and installing latest Groove DSP release..."
LATEST_RELEASE_URL=$(curl -fsSL https://api.github.com/repos/dubyte/groovedsp/releases/latest | jq -r '.assets[] | select(.name | endswith(".deb")) | .browser_download_url' | head -1)

if [ -z "$LATEST_RELEASE_URL" ] || [ "$LATEST_RELEASE_URL" = "null" ]; then
    echo "Error: Could not find latest release .deb asset on GitHub Releases."
    exit 1
fi

TMP_DEB="/tmp/groovedsp_install.deb"
wget -qO "$TMP_DEB" "$LATEST_RELEASE_URL"
apt-get install -y "$TMP_DEB"
rm -f "$TMP_DEB"

echo "[4/5] Ensuring Carla standalone host is staged in /opt/groovedsp..."
if [ ! -f /opt/groovedsp/lib/libcarla_standalone2.so ] || [ ! -f /opt/groovedsp/frontend/carla_backend.py ]; then
    echo "Building Carla standalone natively for $(uname -m) (one-time setup)..."
    CARLA_TMP="/tmp/carla-build"
    rm -rf "$CARLA_TMP"
    git clone --recursive --depth 1 https://github.com/falkTX/Carla.git "$CARLA_TMP"
    make -C "$CARLA_TMP" NOOPT=true HAVE_HYLIA=false -j"$(nproc)"
    mkdir -p /opt/groovedsp/lib /opt/groovedsp/frontend
    if [ -f "$CARLA_TMP/build/modules/Release/libcarla_standalone2.so" ]; then
        cp "$CARLA_TMP/build/modules/Release/libcarla_standalone2.so" /opt/groovedsp/lib/
    elif [ -f "$CARLA_TMP/bin/libcarla_standalone2.so" ]; then
        cp "$CARLA_TMP/bin/libcarla_standalone2.so" /opt/groovedsp/lib/
    else
        make -C "$CARLA_TMP" install
        cp /usr/local/lib/carla/libcarla_standalone2.so /opt/groovedsp/lib/
    fi
    cp -r "$CARLA_TMP/source/frontend/"* /opt/groovedsp/frontend/
    chown -R groovedsp:groovedsp /opt/groovedsp/lib /opt/groovedsp/frontend
    chmod -R 755 /opt/groovedsp/lib /opt/groovedsp/frontend
    rm -rf "$CARLA_TMP"
    systemctl restart groovedsp.service || true
fi

echo "[5/5] Verifying installation..."
if systemctl is-active --quiet groovedsp 2>/dev/null; then
    echo "✓ Audio pipeline is running"
else
    echo "Audio pipeline will start after reboot (HiFiBerry overlay needs first boot)"
fi
if systemctl is-active --quiet groovedsp-web 2>/dev/null; then
    echo "✓ Web dashboard is running"
else
    echo "Web dashboard will start after reboot"
fi

echo ""
echo "==========================================="
echo " Installation Complete!"
echo ""
echo " Please REBOOT now to apply the HiFiBerry overlay:"
echo "   sudo reboot"
echo ""
echo " After reboot, open in a browser:"
echo "   http://groovedsp.local:5000"
echo ""
echo " Verify from the terminal:"
echo "   curl http://localhost:5000/status"
echo "==========================================="
