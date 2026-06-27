#!/bin/bash
# Groove DSP — Safe Uninstaller
# Removes installed files and services. Config and noise fingerprint are kept
# unless --purge is passed.
#
# Usage:
#   curl ... | sudo bash                    # safe: keeps config + fingerprint
#   curl ... | sudo bash -s -- --purge      # removes everything

set -e

PURGE=false
if [ "${1:-}" = "--purge" ]; then
    PURGE=true
fi

RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'; NC='\033[0m'

if [ "$EUID" -ne 0 ]; then
    echo "Please run as root: sudo bash uninstall.sh"
    exit 1
fi

echo "==========================================="
echo "   Groove DSP — Uninstaller"
echo "==========================================="

# 1. Stop and disable services
echo "[1/4] Stopping services..."
systemctl stop groovedsp.service 2>/dev/null || true
systemctl stop groovedsp-web.service 2>/dev/null || true
systemctl disable groovedsp.service 2>/dev/null || true
systemctl disable groovedsp-web.service 2>/dev/null || true

# 2. Remove systemd units
echo "[2/4] Removing systemd units..."
rm -f /etc/systemd/system/groovedsp.service
rm -f /etc/systemd/system/groovedsp-web.service
rm -rf /etc/systemd/system/groovedsp.service.d
systemctl daemon-reload

# 3. Remove installed files
echo "[3/4] Removing installed files..."
rm -f /usr/lib/ladspa/svnr.so
rm -rf /opt/groovedsp

# Remove legacy .ladspa copies that might shadow
for home in /home/*; do
    [ -f "$home/.ladspa/svnr.so" ] && rm -f "$home/.ladspa/svnr.so"
done

# 4. Config and user
if $PURGE; then
    echo "[4/4] Purging config and user data..."
    for home in /home/*; do
        [ -d "$home/.config/groovedsp" ] && rm -rf "$home/.config/groovedsp"
    done
    [ -d /var/lib/groovedsp ] && rm -rf /var/lib/groovedsp
    if id groovedsp &>/dev/null; then
        userdel groovedsp 2>/dev/null || true
    fi
    if getent group groovedsp >/dev/null 2>&1; then
        groupdel groovedsp 2>/dev/null || true
    fi
    echo "All config, fingerprints, and the groovedsp user removed."
else
    echo "[4/4] Keeping config and noise fingerprint."
    echo "      Config: ~/.config/groovedsp/ (preserved)"
    echo "      To fully purge, re-run with: --purge"
fi

echo ""
echo "==========================================="
echo " Groove DSP uninstalled successfully."
echo ""
echo " Note: The HiFiBerry overlay in /boot/firmware/config.txt"
echo "       was NOT modified. If you no longer use the HAT, remove"
echo "       the dtoverlay=hifiberry-dacplusadcpro line manually."
echo "==========================================="
