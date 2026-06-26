#!/bin/bash
# GrooveDSP - Automated Raspberry Pi Appliance Installer
# Run via: curl -sSL https://raw.githubusercontent.com/dubyte/groovedsp/main/install.sh | sudo bash
set -e

if [ "$EUID" -ne 0 ]; then
  echo "Please run as root (or use sudo bash)"
  exit 1
fi

echo "==========================================="
echo "   Groove DSP - Automated Installer"
echo "==========================================="

echo "[1/4] Installing system dependencies and KXStudio repo..."
apt-get update
apt-get install -y wget curl software-properties-common jq

# Add KXStudio Repository for Carla Standalone
wget -qO kxstudio.deb https://launchpad.net/~kxstudio-debian/+archive/ubuntu/kxstudio/+files/kxstudio-repos_11.0.3_all.deb
dpkg -i kxstudio.deb
apt-get update
apt-get install -y carla-standalone
rm kxstudio.deb

echo "[2/4] Configuring Raspberry Pi Boot Overlay..."
CONFIG_FILE="/boot/firmware/config.txt"
if ! grep -q "hifiberry-dacplusadcpro" "$CONFIG_FILE"; then
    echo "" >> "$CONFIG_FILE"
    echo "# Groove DSP HiFiBerry Configuration" >> "$CONFIG_FILE"
    echo "dtparam=audio=off" >> "$CONFIG_FILE"
    echo "dtoverlay=vc4-kms-v3d,noaudio" >> "$CONFIG_FILE"
    echo "force_eeprom_read=0" >> "$CONFIG_FILE"
    echo "dtoverlay=hifiberry-dacplusadcpro" >> "$CONFIG_FILE"
    echo "Added HiFiBerry configuration to $CONFIG_FILE"
else
    echo "Boot config already configured for HiFiBerry."
fi

echo "[3/4] Downloading latest Groove DSP release..."
LATEST_RELEASE_URL=$(curl -s https://api.github.com/repos/dubyte/groovedsp/releases/latest | jq -r '.assets[] | select(.name | endswith(".deb")) | .browser_download_url')

if [ -z "$LATEST_RELEASE_URL" ] || [ "$LATEST_RELEASE_URL" == "null" ]; then
    echo "Error: Could not find latest release .deb file. Make sure a Release is published on GitHub."
    exit 1
fi

wget -qO groovedsp.deb "$LATEST_RELEASE_URL"

echo "[4/4] Installing Groove DSP package..."
apt-get install -y ./groovedsp.deb
rm groovedsp.deb

echo "==========================================="
echo " Installation Complete!"
echo " Please REBOOT your Raspberry Pi now to apply hardware changes."
echo " After rebooting, Groove DSP will start automatically."
echo "==========================================="
