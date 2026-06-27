# Groove DSP Installation Guide

Deploy Groove DSP to a Raspberry Pi 5 with HiFiBerry DAC2 ADC Pro HAT.

## Prerequisites

- Raspberry Pi 5 running Raspberry Pi OS Lite (64-bit, Debian Bookworm or newer)
- HiFiBerry DAC2 ADC Pro HAT installed
- Internet access on the Pi
- `config.txt` already configured with the HiFiBerry overlay (see below)

## Quick Deploy (developer → own Pi)

From your laptop, inside the groovedsp repo:

```bash
./deploy.sh
```

This syncs the codebase to the Pi, compiles everything natively, installs systemd services, and starts the pipeline. Optionally, specify a custom SSH target and service user:

```bash
./deploy.sh pi@vinyl.local             # custom host
./deploy.sh dubyte@groovedsp.local groovedsp:groovedsp  # production user
```

If Carla (the JACK host) is not found on the Pi, the script offers to clone and build it automatically.

## Manual Setup (on the Pi)

### 1. Install system dependencies

```bash
sudo apt update
sudo apt install -y jackd2 libjack-jackd2-0 git cargo rustc \
    build-essential alsa-utils python3-pip python3-venv
sudo usermod -a -G audio $USER
sudo reboot
```

### 2. Build Carla standalone

```bash
mkdir -p ~/Downloads/builds
cd ~/Downloads/builds
git clone --recursive https://github.com/falkTX/Carla.git
cd Carla
make NOOPT=true HAVE_HYLIA=false -j$(nproc)
sudo make install
```

### 3. Build and run Groove DSP

```bash
git clone https://github.com/dubyte/groovedsp.git
cd groovedsp
cd plugins/svnr && cargo build --release && cd ../..
mkdir -p ~/.ladspa && cp plugins/svnr/target/release/libsvnr.so ~/.ladspa/svnr.so
python3 -m venv venv && source venv/bin/activate
pip install -r requirements.txt
export CARLA_FRONTEND_PATH="$HOME/Downloads/builds/Carla/source/frontend"
./run.sh &
python backend/run_web.py
```

### 4. Boot config (`/boot/firmware/config.txt`)

```ini
dtparam=audio=off
dtoverlay=vc4-kms-v3d,noaudio
force_eeprom_read=0
dtoverlay=hifiberry-dacplusadcpro
```

## Production Install (systemd)

After manual setup, install as persistent services:

```bash
sudo cp systemd/groovedsp.service /etc/systemd/system/
sudo cp systemd/groovedsp-web.service /etc/systemd/system/
sudo mkdir -p /etc/systemd/system/groovedsp.service.d
sudo cp systemd/groovedsp.service.d/realtime.conf /etc/systemd/system/groovedsp.service.d/
# Edit the service files to match your user, home, and Carla path
sudo systemctl daemon-reload
sudo systemctl enable --now groovedsp groovedsp-web
```

The web dashboard will be available at `http://<pi-ip>:5000`.

## .deb Package (for distribution)

```bash
./package_deb.sh        # cross-compiles for arm64, builds groovedsp.deb
sudo apt install ./groovedsp.deb
```

Note: the `.deb` currently requires Carla to be pre-installed manually. See P0.1 in the improvement plan.
