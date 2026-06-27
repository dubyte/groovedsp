# Groove DSP Installation Guide

## Prerequisites

1. Raspberry Pi 5 with **Raspberry Pi OS Lite (64‑bit)** flashed.
2. SSH enabled (set in Raspberry Pi Imager).
3. HiFiBerry DAC2 ADC Pro HAT physically mounted on the Pi GPIO.
4. Turntable → phono pre‑amp → RCA‑to‑3.5mm → HiFiBerry ADC input.
5. HiFiBerry DAC output (RCA) → amplifier → speakers.

## Quick Install (recommended)

SSH into your Pi and run:

```bash
curl -sSL https://raw.githubusercontent.com/dubyte/groovedsp/main/install.sh | sudo bash
```

This installs all dependencies, configures the HiFiBerry boot overlay, downloads the
latest release, and sets up systemd services. **Reboot when finished:**

```bash
sudo reboot
```

After reboot, open `http://groovedsp.local:5000` in a browser — the dashboard should
be live. Verify from the terminal: `curl http://localhost:5000/status`.

## Manual Install (from source)

If you prefer to build from source (e.g. for development or if no release is available):

```bash
# 1. Install system dependencies
sudo apt update
sudo apt install -y jackd2 libjack-jackd2-0 git cargo rustc \
    build-essential alsa-utils python3-pip python3-venv
sudo usermod -a -G audio $USER

# 2. Build Carla standalone
mkdir -p ~/Downloads/builds && cd ~/Downloads/builds
git clone --recursive https://github.com/falkTX/Carla.git
cd Carla && make NOOPT=true HAVE_HYLIA=false -j$(nproc) && sudo make install

# 3. Clone and build Groove DSP
git clone https://github.com/dubyte/groovedsp.git
cd groovedsp
cd plugins/svnr && cargo build --release && cd ../..
mkdir -p ~/.ladspa && cp plugins/svnr/target/release/libsvnr.so ~/.ladspa/svnr.so
python3 -m venv venv && source venv/bin/activate
pip install -r requirements.txt

# 4. Configure boot overlay (add to /boot/firmware/config.txt)
#   dtparam=audio=off
#   dtoverlay=vc4-kms-v3d,noaudio
#   force_eeprom_read=0
#   dtoverlay=hifiberry-dacplusadcpro

# 5. Reboot
sudo reboot

# 6. After reboot, run manually or install services
export CARLA_FRONTEND_PATH="$HOME/Downloads/builds/Carla/source/frontend"
./run.sh &
python backend/run_web.py
```

## Developer Deploy (from laptop)

If you're modifying the code and want to push to your Pi:

```bash
./deploy.sh                           # sync, compile, install, restart
./deploy.sh pi@vinyl.local            # custom SSH host
```

See [DEVELOPMENT.md](DEVELOPMENT.md) for the full dev workflow.
