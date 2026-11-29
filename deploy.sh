#!/bin/bash
# Groove DSP — Deploy to Raspberry Pi (Fresh-Image Bootstrap + Fast Dev Sync)
# Syncs the current groovedsp tree to the Pi, bootstraps missing OS/Rust/Carla/boot
# dependencies on a fresh Raspberry Pi OS Lite (64-bit) image, compiles natively,
# installs systemd services, and restarts.
#
# Usage: ./deploy.sh [ssh_user] [service_user:group]
#   ssh_user           – SSH target (default: dubyte@groovedsp.local)
#   service_user:group – systemd service owner (default: dubyte:dubyte)

set -e

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" &> /dev/null && pwd)

SSH_DEST="${1:-dubyte@groovedsp.local}"
SERVICE_OWNER="${2:-dubyte:dubyte}"
SERVICE_USER="${SERVICE_OWNER%%:*}"
SERVICE_GROUP="${SERVICE_OWNER#*:}"
[ "$SERVICE_GROUP" = "$SERVICE_OWNER" ] && SERVICE_GROUP="$SERVICE_USER"
REMOTE_DIR="~/groovedsp"

RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'; BLUE='\033[0;34m'; NC='\033[0m'

echo -e "${BLUE}=== Groove DSP Deploy ===${NC}"
echo -e "Target : ${YELLOW}$SSH_DEST${NC}"
echo -e "Service: ${YELLOW}$SERVICE_USER:$SERVICE_GROUP${NC}"

cd "$SCRIPT_DIR"
BRANCH=$(git symbolic-ref --short HEAD 2>/dev/null || git rev-parse --short HEAD)
echo -e "Branch : ${YELLOW}$BRANCH${NC}"

UNCOMMITTED=$(git status --porcelain)
if [ "$BRANCH" = "main" ] && [ -n "$UNCOMMITTED" ]; then
    echo -e "${YELLOW}Warning: uncommitted changes on main — deploying dirty state.${NC}"
    echo "$UNCOMMITTED"
fi

# Ensure rsync exists on freshly flashed Pi OS Lite images before syncing
ssh "$SSH_DEST" "command -v rsync >/dev/null 2>&1 || (sudo apt-get update && sudo apt-get install -y rsync)"

echo -e "${BLUE}Syncing code to $SSH_DEST:$REMOTE_DIR ...${NC}"
rsync -avz --delete \
    --exclude='.git' --exclude='target' --exclude='build_deb' \
    --exclude='venv' --exclude='__pycache__' --exclude='.ruff_cache' \
    --exclude='*.deb' \
    "$SCRIPT_DIR/" "${SSH_DEST}:${REMOTE_DIR}/"
echo -e "${GREEN}Sync done.${NC}"

echo -e "${BLUE}Building and installing on Pi...${NC}"

REMOTE_SCRIPT="/tmp/groovedsp-deploy.sh"

ssh "$SSH_DEST" "cat > $REMOTE_SCRIPT" << 'DEPLOY_EOF'
set -e
RED="\033[0;31m"; GREEN="\033[0;32m"; YELLOW="\033[1;33m"; BLUE="\033[0;34m"; NC="\033[0m"
REBOOT_NEEDED=0

sudo -v

# ---- warn if root filesystem is read-only overlayroot ----
ROOT_FSTYPE=$(findmnt -n -o FSTYPE / 2>/dev/null || echo "")
if [ "$ROOT_FSTYPE" = "overlay" ]; then
    echo -e "${YELLOW}⚠️  WARNING: Root filesystem is an 'overlayroot' RAM tmpfs!${NC}"
    echo -e "${YELLOW}   Deployed changes will work immediately in RAM, but will vanish on reboot.${NC}"
    echo -e "${YELLOW}   To persist to SD card: sudo raspi-config nonint do_overlayfs 1 && sudo reboot${NC}"
fi

# ---- bootstrap system dependencies if missing (fast no-op once installed) ----
REQUIRED_PKGS=(
    git curl build-essential pkg-config
    jackd2 libjack-jackd2-dev liblo-dev libasound2-dev libsndfile1-dev
    alsa-utils python3-venv python3-pip python3-dev
)
MISSING_PKGS=()
for pkg in "${REQUIRED_PKGS[@]}"; do
    if ! dpkg -s "$pkg" >/dev/null 2>&1; then
        MISSING_PKGS+=("$pkg")
    fi
done
if [ "${#MISSING_PKGS[@]}" -gt 0 ]; then
    echo -e "${YELLOW}Installing missing system packages: ${MISSING_PKGS[*]} ...${NC}"
    sudo DEBIAN_FRONTEND=noninteractive apt-get update
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y "${MISSING_PKGS[@]}"
fi

# ---- create service user if needed & enforce audio group membership ----
if ! getent group "$SERVICE_GROUP" >/dev/null; then
    echo -e "${YELLOW}Creating group $SERVICE_GROUP...${NC}"
    sudo groupadd -r "$SERVICE_GROUP" 2>/dev/null || sudo groupadd "$SERVICE_GROUP"
fi
if ! getent passwd "$SERVICE_USER" >/dev/null; then
    echo -e "${YELLOW}Creating user $SERVICE_USER (audio group)...${NC}"
    sudo useradd -r -g "$SERVICE_GROUP" -G audio -d "/var/lib/$SERVICE_USER" -m -s /sbin/nologin -c "Groove DSP" "$SERVICE_USER" 2>/dev/null || \
    sudo useradd -g "$SERVICE_GROUP" -G audio -d "/var/lib/$SERVICE_USER" -m "$SERVICE_USER"
elif ! id -nG "$SERVICE_USER" | tr ' ' '\n' | grep -qx "audio"; then
    echo -e "${YELLOW}Adding $SERVICE_USER to 'audio' group...${NC}"
    sudo usermod -aG audio "$SERVICE_USER"
fi

REAL_HOME=$(getent passwd "$SERVICE_USER" | cut -d: -f6 || echo "/var/lib/$SERVICE_USER")

# ---- configure HiFiBerry Pi 5 boot overlay if missing ----
BOOT_CFG=""
if [ -f /boot/firmware/config.txt ]; then
    BOOT_CFG="/boot/firmware/config.txt"
elif [ -f /boot/config.txt ]; then
    BOOT_CFG="/boot/config.txt"
fi
if [ -n "$BOOT_CFG" ] && ! grep -q "^dtoverlay=hifiberry-dacplusadcpro" "$BOOT_CFG"; then
    echo -e "${YELLOW}Configuring HiFiBerry DAC2 ADC Pro boot overlay in $BOOT_CFG ...${NC}"
    sudo sed -i 's/^dtparam=audio=on/dtparam=audio=off/' "$BOOT_CFG"
    sudo sed -i 's/^dtoverlay=vc4-kms-v3d$/dtoverlay=vc4-kms-v3d,noaudio/' "$BOOT_CFG"
    {
        echo ""
        echo "# Groove DSP HiFiBerry DAC2 ADC Pro Configuration"
        grep -q "^dtparam=audio=off" "$BOOT_CFG" || echo "dtparam=audio=off"
        grep -q "^dtoverlay=vc4-kms-v3d,noaudio" "$BOOT_CFG" || echo "dtoverlay=vc4-kms-v3d,noaudio"
        grep -q "^force_eeprom_read=0" "$BOOT_CFG" || echo "force_eeprom_read=0"
        echo "dtoverlay=hifiberry-dacplusadcpro"
    } | sudo tee -a "$BOOT_CFG" >/dev/null
    REBOOT_NEEDED=1
fi

# ---- ensure Rust >= 1.85 (required for Cargo edition 2024) ----
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
need_rustup=1
if command -v rustc >/dev/null 2>&1 && command -v cargo >/dev/null 2>&1; then
    RUST_MINOR=$(rustc --version | awk '{print $2}' | cut -d. -f2)
    RUST_MAJOR=$(rustc --version | awk '{print $2}' | cut -d. -f1)
    if [ "${RUST_MAJOR:-0}" -gt 1 ] || { [ "${RUST_MAJOR:-0}" -eq 1 ] && [ "${RUST_MINOR:-0}" -ge 85 ]; }; then
        need_rustup=0
    fi
fi
if [ "$need_rustup" -eq 1 ]; then
    echo -e "${YELLOW}Installing modern Rust toolchain via rustup (required for edition 2024)...${NC}"
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
    . "$HOME/.cargo/env"
fi

# ---- check / build Carla ----
CARLA_DIR="$HOME/Downloads/builds/Carla"
CARLA_FRONTEND="$CARLA_DIR/source/frontend/carla_backend.py"
CARLA_LIB="/usr/local/lib/carla/libcarla_standalone2.so"

carla_ok() {
    { [ -f /opt/groovedsp/frontend/carla_backend.py ] && [ -f /opt/groovedsp/lib/libcarla_standalone2.so ]; } || \
    { [ -f "$CARLA_FRONTEND" ] && [ -f "$CARLA_LIB" ]; }
}

if ! carla_ok; then
    echo -e "${BLUE}Building Carla standalone host from source (first-time setup)...${NC}"
    mkdir -p "$(dirname "$CARLA_DIR")"
    if [ ! -d "$CARLA_DIR" ]; then
        git clone --recursive --depth 1 https://github.com/falkTX/Carla.git "$CARLA_DIR"
    fi
    cd "$CARLA_DIR"
    make NOOPT=true HAVE_HYLIA=false -j"$(nproc)"
    sudo make install
    echo -e "${GREEN}Carla build complete.${NC}"
fi
echo -e "${GREEN}Carla: OK${NC}"

# ---- compile Rust plugin ----
echo -e "${BLUE}Compiling SVNR LADSPA plugin...${NC}"
cd ~/groovedsp/plugins/svnr
RUSTFLAGS="-C target-cpu=cortex-a76" cargo build --release

echo -e "${BLUE}Installing plugin...${NC}"
sudo mkdir -p /usr/lib/ladspa
sudo cp target/release/libsvnr.so /usr/lib/ladspa/svnr.so
sudo chmod 755 /usr/lib/ladspa/svnr.so

rm -f "$HOME/.ladspa/svnr.so"
[ -f "$REAL_HOME/.ladspa/svnr.so" ] && sudo rm -f "$REAL_HOME/.ladspa/svnr.so"

# ---- install application code & bundle Carla runtime into /opt/groovedsp ----
echo -e "${BLUE}Installing app to /opt/groovedsp...${NC}"
sudo mkdir -p /opt/groovedsp/lib /opt/groovedsp/frontend
sudo cp -r ~/groovedsp/backend /opt/groovedsp/
sudo cp ~/groovedsp/run.sh /opt/groovedsp/
sudo cp ~/groovedsp/requirements.txt /opt/groovedsp/
if [ -f "$CARLA_LIB" ]; then
    sudo cp "$CARLA_LIB" /opt/groovedsp/lib/
fi
if [ -d "$CARLA_DIR/source/frontend" ]; then
    sudo cp -r "$CARLA_DIR/source/frontend/"* /opt/groovedsp/frontend/
fi
sudo chmod +x /opt/groovedsp/run.sh
sudo chmod +x /opt/groovedsp/backend/*.py

# ---- python venv ----
if [ ! -d /opt/groovedsp/venv ]; then
    echo -e "${YELLOW}Creating Python venv...${NC}"
    sudo python3 -m venv /opt/groovedsp/venv
    sudo /opt/groovedsp/venv/bin/pip install --upgrade pip
fi
echo -e "${BLUE}Installing Python deps...${NC}"
sudo /opt/groovedsp/venv/bin/pip install -r /opt/groovedsp/requirements.txt

sudo mkdir -p "/var/lib/$SERVICE_USER"
sudo chown -R "${SERVICE_USER}:${SERVICE_GROUP}" /opt/groovedsp
sudo chown -R "${SERVICE_USER}:${SERVICE_GROUP}" "/var/lib/$SERVICE_USER"

# ---- systemd ----
echo -e "${BLUE}Installing systemd units...${NC}"
sudo cp ~/groovedsp/systemd/groovedsp.service /etc/systemd/system/
sudo cp ~/groovedsp/systemd/groovedsp-web.service /etc/systemd/system/

sudo sed -i "s/^User=groovedsp/User=${SERVICE_USER}/" /etc/systemd/system/groovedsp.service
sudo sed -i "s|Environment=\"HOME=/var/lib/groovedsp\"|Environment=\"HOME=${REAL_HOME}\"|" /etc/systemd/system/groovedsp.service
sudo sed -i "s|^Environment=\"CARLA_FRONTEND_PATH=.*\"|Environment=\"CARLA_FRONTEND_PATH=/opt/groovedsp/frontend\"|" /etc/systemd/system/groovedsp.service
sudo sed -i "s|^Environment=\"LD_LIBRARY_PATH=.*\"|Environment=\"LD_LIBRARY_PATH=/opt/groovedsp/lib:/usr/local/lib/carla\"|" /etc/systemd/system/groovedsp.service

sudo sed -i "s/^User=groovedsp/User=${SERVICE_USER}/" /etc/systemd/system/groovedsp-web.service
if ! grep -q "Environment=\"HOME=" /etc/systemd/system/groovedsp-web.service; then
    sudo sed -i "/^User=/a Environment=\"HOME=${REAL_HOME}\"" /etc/systemd/system/groovedsp-web.service
else
    sudo sed -i "s|Environment=\"HOME=.*\"|Environment=\"HOME=${REAL_HOME}\"|" /etc/systemd/system/groovedsp-web.service
fi

sudo mkdir -p /etc/systemd/system/groovedsp.service.d
sudo cp ~/groovedsp/systemd/groovedsp.service.d/realtime.conf /etc/systemd/system/groovedsp.service.d/

sudo systemctl daemon-reload

echo -e "${BLUE}Restarting services...${NC}"
for svc in groovedsp groovedsp-web; do
    if ! systemctl is-enabled --quiet "$svc" 2>/dev/null; then
        sudo systemctl enable "$svc"
    fi
done

sudo systemctl restart groovedsp.service
sudo systemctl restart groovedsp-web.service

echo ""
echo -e "${GREEN}========================================${NC}"
echo -e "${GREEN} Groove DSP deployed successfully!${NC}"
echo -e "${GREEN} Dashboard: http://groovedsp.local:5000${NC}"
if [ "$REBOOT_NEEDED" -eq 1 ]; then
    echo -e "${YELLOW} ⚠️  Boot overlay updated — REBOOT REQUIRED: sudo reboot${NC}"
fi
echo -e "${GREEN}========================================${NC}"
DEPLOY_EOF

ssh -t "$SSH_DEST" "SERVICE_USER='$SERVICE_USER' SERVICE_GROUP='$SERVICE_GROUP' bash -l $REMOTE_SCRIPT"
