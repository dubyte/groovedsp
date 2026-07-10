#!/bin/bash
# Groove DSP — Deploy to Raspberry Pi
# Syncs the current groovedsp tree to the Pi, compiles natively, installs
# as systemd services, and restarts. Run from the groovedsp repo root.
#
# Usage: ./deploy.sh [ssh_user] [service_user:group]
#   ssh_user         – SSH target (default: dubyte@groovedsp.local)
#   service_user:group – systemd service owner (default: dubyte:dubyte)
#
# Examples:
#   ./deploy.sh                           # dubyte@groovedsp.local, user dubyte
#   ./deploy.sh pi@vinyl.local            # custom host
#   ./deploy.sh dubyte@groovedsp.local groovedsp:groovedsp  # production user

set -e

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" &> /dev/null && pwd)

# ---- config ----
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

# ---- git state ----
cd "$SCRIPT_DIR"
BRANCH=$(git symbolic-ref --short HEAD 2>/dev/null || git rev-parse --short HEAD)
echo -e "Branch : ${YELLOW}$BRANCH${NC}"

UNCOMMITTED=$(git status --porcelain)
if [ "$BRANCH" = "main" ] && [ -n "$UNCOMMITTED" ]; then
    echo -e "${YELLOW}Warning: uncommitted changes on main — deploying dirty state.${NC}"
    echo "$UNCOMMITTED"
fi

# ---- sync ----
echo -e "${BLUE}Syncing code to $SSH_DEST:$REMOTE_DIR ...${NC}"
rsync -avz --delete \
    --exclude='.git' --exclude='target' --exclude='build_deb' \
    --exclude='venv' --exclude='__pycache__' --exclude='.ruff_cache' \
    --exclude='*.deb' \
    "$SCRIPT_DIR/" "${SSH_DEST}:${REMOTE_DIR}/"
echo -e "${GREEN}Sync done.${NC}"

# ---- remote build & install ----
echo -e "${BLUE}Building and installing on Pi...${NC}"

REMOTE_SCRIPT="/tmp/groovedsp-deploy.sh"

ssh "$SSH_DEST" "cat > $REMOTE_SCRIPT" << 'DEPLOY_EOF'
set -e
RED="\033[0;31m"; GREEN="\033[0;32m"; YELLOW="\033[1;33m"; BLUE="\033[0;34m"; NC="\033[0m"

# ---- create service user if needed ----
if ! getent group "$SERVICE_GROUP" >/dev/null; then
    echo -e "${YELLOW}Creating group $SERVICE_GROUP...${NC}"
    sudo groupadd -r "$SERVICE_GROUP" 2>/dev/null || sudo groupadd "$SERVICE_GROUP"
fi
if ! getent passwd "$SERVICE_USER" >/dev/null; then
    echo -e "${YELLOW}Creating user $SERVICE_USER (audio group)...${NC}"
    sudo useradd -r -g "$SERVICE_GROUP" -G audio -d "/var/lib/$SERVICE_USER" -m -s /sbin/nologin -c "Groove DSP" "$SERVICE_USER" 2>/dev/null || \
    sudo useradd -g "$SERVICE_GROUP" -G audio -d "/var/lib/$SERVICE_USER" -m "$SERVICE_USER"
fi

REAL_HOME=$(getent passwd "$SERVICE_USER" | cut -d: -f6 || echo "/var/lib/$SERVICE_USER")

# ---- check / build Carla ----
CARLA_DIR="$HOME/Downloads/builds/Carla"
CARLA_FRONTEND="$CARLA_DIR/source/frontend/carla_backend.py"
CARLA_LIB="/usr/local/lib/carla/libcarla_standalone2.so"

carla_ok() { [ -f "$CARLA_FRONTEND" ] && [ -f "$CARLA_LIB" ]; }

if ! carla_ok; then
    echo -e "${YELLOW}Carla standalone not found.${NC}"
    echo -e "  Expected: ${YELLOW}$CARLA_FRONTEND${NC}"
    echo -e "  Expected: ${YELLOW}$CARLA_LIB${NC}"
    echo ""
    if [ -t 0 ]; then
        read -r -p "Build Carla from source into $CARLA_DIR? [Y/n] " answer
    else
        answer="y"
        echo -e "${YELLOW}No TTY — automatically building Carla...${NC}"
    fi
    if [ -z "$answer" ] || [[ "$answer" =~ ^[Yy] ]]; then
        echo -e "${BLUE}Cloning and building Carla (this takes a while)...${NC}"
        mkdir -p "$(dirname "$CARLA_DIR")"
        if [ ! -d "$CARLA_DIR" ]; then
            git clone --recursive https://github.com/falkTX/Carla.git "$CARLA_DIR"
        fi
        cd "$CARLA_DIR"
        make NOOPT=true HAVE_HYLIA=false -j"$(nproc)"
        sudo make install
        echo -e "${GREEN}Carla build complete.${NC}"
    else
        echo -e "${RED}Aborting: Carla is required. Build it manually:${NC}"
        echo "  mkdir -p ~/Downloads/builds && cd ~/Downloads/builds"
        echo "  git clone --recursive https://github.com/falkTX/Carla.git"
        echo "  cd Carla && make NOOPT=true HAVE_HYLIA=false -j\$(nproc) && sudo make install"
        exit 1
    fi
fi

echo -e "${GREEN}Carla: OK${NC}"

sudo -v  # pre-validate sudo

# ---- compile Rust plugin ----
echo -e "${BLUE}Compiling SVNR LADSPA plugin...${NC}"
cd ~/groovedsp/plugins/svnr
RUSTFLAGS="-C target-cpu=cortex-a76" cargo build --release

echo -e "${BLUE}Installing plugin...${NC}"
sudo mkdir -p /usr/lib/ladspa
sudo cp target/release/libsvnr.so /usr/lib/ladspa/svnr.so
sudo chmod 755 /usr/lib/ladspa/svnr.so

# Remove stale local copies that could shadow the system install
rm -f "$HOME/.ladspa/svnr.so"
[ -f "$REAL_HOME/.ladspa/svnr.so" ] && sudo rm -f "$REAL_HOME/.ladspa/svnr.so"

# ---- install application code ----
echo -e "${BLUE}Installing app to /opt/groovedsp...${NC}"
sudo mkdir -p /opt/groovedsp
sudo cp -r ~/groovedsp/backend /opt/groovedsp/
sudo cp ~/groovedsp/run.sh /opt/groovedsp/
sudo cp ~/groovedsp/requirements.txt /opt/groovedsp/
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

# ---- cleanup legacy ----
echo -e "${BLUE}Cleaning up legacy services...${NC}"
for svc in dcrackler dcrackler-web; do
    systemctl is-active --quiet "$svc" 2>/dev/null && sudo systemctl stop "$svc" || true
    systemctl is-enabled --quiet "$svc" 2>/dev/null && sudo systemctl disable "$svc" || true
    [ -f "/etc/systemd/system/${svc}.service" ] && sudo rm -f "/etc/systemd/system/${svc}.service"
done

# Remove legacy user services
for f in "$HOME/.config/systemd/user/dcrackler-web.service" \
         "$HOME/.config/systemd/user/groovedsp-web.service"; do
    if [ -f "$f" ]; then
        bn=$(basename "$f" .service)
        systemctl --user disable --now "$bn" 2>/dev/null || true
        rm -f "$f"
    fi
done

# ---- systemd ----
echo -e "${BLUE}Installing systemd units...${NC}"
sudo cp ~/groovedsp/systemd/groovedsp.service /etc/systemd/system/
sudo cp ~/groovedsp/systemd/groovedsp-web.service /etc/systemd/system/

# Inject dynamic user, home, and Carla path
sudo sed -i "s/^User=groovedsp/User=${SERVICE_USER}/" /etc/systemd/system/groovedsp.service
sudo sed -i "s|Environment=\"HOME=/var/lib/groovedsp\"|Environment=\"HOME=${REAL_HOME}\"|" /etc/systemd/system/groovedsp.service
sudo sed -i "/^Environment=\"HOME/a Environment=\"CARLA_FRONTEND_PATH=${HOME}/Downloads/builds/Carla/source/frontend\"" /etc/systemd/system/groovedsp.service

sudo sed -i "s/^User=groovedsp/User=${SERVICE_USER}/" /etc/systemd/system/groovedsp-web.service
if ! grep -q "Environment=\"HOME=" /etc/systemd/system/groovedsp-web.service; then
    sudo sed -i "/^User=/a Environment=\"HOME=${REAL_HOME}\"" /etc/systemd/system/groovedsp-web.service
else
    sudo sed -i "s|Environment=\"HOME=.*\"|Environment=\"HOME=${REAL_HOME}\"|" /etc/systemd/system/groovedsp-web.service
fi

sudo mkdir -p /etc/systemd/system/groovedsp.service.d
sudo cp ~/groovedsp/systemd/groovedsp.service.d/realtime.conf /etc/systemd/system/groovedsp.service.d/

sudo systemctl daemon-reload

# ---- restart ----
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
echo -e "${GREEN}========================================${NC}"
DEPLOY_EOF

ssh -t "$SSH_DEST" "SERVICE_USER='$SERVICE_USER' SERVICE_GROUP='$SERVICE_GROUP' bash -l $REMOTE_SCRIPT"

echo -e "${GREEN}Done.${NC}"
