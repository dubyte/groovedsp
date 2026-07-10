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

echo "[0/5] Checking for HiFiBerry HAT..."
if ! aplay -l 2>/dev/null | grep -q "hifiberry\|sndrpihifiberry"; then
    echo ""
    echo "⚠️  HiFiBerry DAC2 ADC Pro not detected. Make sure the HAT is"
    echo "    physically installed on the Pi GPIO header before continuing."
    echo "    The boot overlay will be configured now, but audio requires"
    echo "    the HAT to be present after reboot."
    echo ""
fi

echo "[1/5] Installing system dependencies and KXStudio repo..."
apt-get update
apt-get install -y wget curl software-properties-common jq

# Add KXStudio Repository for Carla Standalone
wget -qO kxstudio.deb https://launchpad.net/~kxstudio-debian/+archive/ubuntu/kxstudio/+files/kxstudio-repos_11.0.3_all.deb
dpkg -i kxstudio.deb
apt-get update
apt-get install -y carla-standalone
rm kxstudio.deb

echo "[2/5] Configuring Raspberry Pi Boot Overlay..."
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

echo "[3/5] Downloading latest Groove DSP release..."
LATEST_RELEASE_URL=$(curl -s https://api.github.com/repos/dubyte/groovedsp/releases/latest | jq -r '.assets[] | select(.name | endswith(".deb")) | .browser_download_url')

if [ -z "$LATEST_RELEASE_URL" ] || [ "$LATEST_RELEASE_URL" == "null" ]; then
    echo "Error: Could not find latest release .deb file. Make sure a Release is published on GitHub."
    exit 1
fi

wget -qO groovedsp.deb "$LATEST_RELEASE_URL"

echo "[4/5] Installing Groove DSP package..."
apt-get install -y ./groovedsp.deb
rm groovedsp.deb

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
echo " After reboot, open this in a browser:"
echo "   http://groovedsp.local:5000"
echo ""
echo " To verify from the terminal:"
echo "   curl http://localhost:5000/status"
echo "==========================================="
