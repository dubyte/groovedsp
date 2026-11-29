# Groove DSP Installation Guide

## Prerequisites

1. Raspberry Pi 5 flashed with **Raspberry Pi OS Lite (64‑bit)** (Bookworm or Trixie).
2. SSH enabled and hostname set (e.g. `groovedsp.local` in Raspberry Pi Imager).
3. HiFiBerry DAC2 ADC Pro HAT physically mounted on the Pi GPIO header.
4. Turntable → phono pre‑amp → RCA‑to‑3.5mm → HiFiBerry ADC input.
5. HiFiBerry DAC output (RCA) → amplifier → speakers.

---

## Option 1: Quick Appliance Install (on the Pi)

SSH into your freshly flashed Pi and run:

```bash
curl -sSL https://raw.githubusercontent.com/dubyte/groovedsp/main/install.sh | sudo bash
```

This installs system & JACK/OSC dependencies, configures the HiFiBerry Pi 5 boot overlay in `/boot/firmware/config.txt`, installs the latest `groovedsp.deb` release, builds/stages Carla standalone into `/opt/groovedsp/` if not already bundled, and enables the systemd services.

**Reboot when finished** so the HiFiBerry I2S overlay loads:

```bash
sudo reboot
```

After reboot, open `http://groovedsp.local:5000` (or verify with `curl http://localhost:5000/status`).

---

## Option 2: Turnkey Developer Deploy (from your laptop to a fresh or existing Pi)

From a clone of this repo on your laptop, `deploy.sh` handles **both** first-time fresh-OS bootstrapping and fast incremental updates:

```bash
# If you re-flashed the SD card under the same hostname, clear the old SSH host key first:
ssh-keygen -R groovedsp.local

./deploy.sh                           # default: dubyte@groovedsp.local (user dubyte)
./deploy.sh pi@vinyl.local            # custom SSH host
./deploy.sh dubyte@groovedsp.local groovedsp:groovedsp  # dedicated daemon user
```

On a brand-new Raspberry Pi OS image, `./deploy.sh` automatically:
1. Installs missing `apt` packages (`jackd2`, `libjack-jackd2-dev`, `liblo-dev`, `libasound2-dev`, `libsndfile1-dev`, `pkg-config`, `build-essential`, `alsa-utils`, `python3-venv`, `rsync`).
2. Installs Rust ≥ 1.85 via `rustup` (required for Cargo `edition = "2024"`).
3. Clones, compiles, and stages Carla standalone (`NOOPT=true HAVE_HYLIA=false`) with JACK + OSC UDP support.
4. Configures `/boot/firmware/config.txt` for the HiFiBerry DAC2 ADC Pro on Pi 5 and warns if a **first-boot `sudo reboot`** is needed.
5. Compiles `libsvnr.so` natively (`-C target-cpu=cortex-a76`), sets up `/opt/groovedsp/venv`, installs `groovedsp.service`, `groovedsp-web.service`, and `realtime.conf` (`LimitRTPRIO=95`), and starts both services.

---

## Option 3: Manual Build from Source (on the Pi)

```bash
# 1. Install system, JACK, and OSC headers (liblo-dev + libjack-jackd2-dev are required for Carla OSC/JACK!)
sudo apt update
sudo apt install -y git curl build-essential pkg-config \
    jackd2 libjack-jackd2-0 libjack-jackd2-dev liblo-dev libasound2-dev libsndfile1-dev \
    alsa-utils python3-pip python3-venv python3-dev
sudo usermod -aG audio "$USER"

# 2. Install Rust >= 1.85 via rustup (Cargo edition 2024)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
source "$HOME/.cargo/env"

# 3. Build Carla standalone
mkdir -p ~/Downloads/builds && cd ~/Downloads/builds
git clone --recursive --depth 1 https://github.com/falkTX/Carla.git
cd Carla && make NOOPT=true HAVE_HYLIA=false -j"$(nproc)" && sudo make install

# 4. Clone Groove DSP and deploy locally
cd ~
git clone https://github.com/dubyte/groovedsp.git
cd groovedsp
# Configure /boot/firmware/config.txt (merge config.txt lines if not present), then reboot:
sudo reboot
```

After reboot, run `./deploy.sh "$USER@localhost" "$USER:$USER"` (or follow [DEVELOPMENT.md](DEVELOPMENT.md)).
