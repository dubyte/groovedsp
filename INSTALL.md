# Groove DSP Installation Guide

This document describes how to clone the repository, install development and runtime dependencies on Raspberry Pi OS (Debian-based), and build the `.deb` installer package.

---

## 📋 Prerequisites

Before proceeding, ensure you have:
1. A **Raspberry Pi 5** running **Raspberry Pi OS Lite (64-bit)** (Debian Bookworm or newer).
2. A **HiFiBerry DAC2 ADC Pro** HAT mounted.
3. The official Raspberry Pi 27W USB-C PSU connected.
4. An internet connection on the Pi.

---

## 🚀 Step-by-Step Installation

### Step 1: Clone the Repository
Clone the codebase to your Raspberry Pi:
```bash
git clone https://github.com/dubyte/groovedsp.git
cd groovedsp
```

### Step 2: Install System Dependencies
Install compiler toolchains, JACK2 audio libraries, Python development packages, and packaging tools:
```bash
sudo apt update
sudo apt install -y jackd2 libjack-jackd2-0 git cmake build-essential alsa-utils libasound2-dev python3-pip python3-venv cargo rustc dpkg-dev
```

*Note on Rust:* The package installer will use the system Rust compiler (`rustc`/`cargo`). If you prefer the latest toolchain, you can install it via rustup:
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source $HOME/.cargo/env
```

Add your user to the `audio` group so the pipeline can schedule high-priority real-time audio threads:
```bash
sudo usermod -a -G audio $USER
```
**Reboot the system** before moving to the next step so the group permission takes effect:
```bash
sudo reboot
```

### Step 3: Compile Carla C++ Host Standalone
Groove DSP uses the Carla standalone library (`libcarla_standalone2.so`) via Python ctypes. Clone and compile it in your user directory:
```bash
mkdir -p ~/Downloads/builds
cd ~/Downloads/builds
git clone --recursive https://github.com/falkTX/Carla.git
cd Carla
make NOOPT=true HAVE_HYLIA=false -j$(nproc)
sudo make install
```

### Step 4: Download VST2 Plugins
Groove DSP uses Airwindows VST2 plugins for pop/click removal and sibilance smoothing.
1. Create a `.vst` folder in your home directory:
   ```bash
   mkdir -p ~/.vst
   ```
2. Download the Linux AArch64 (ARM 64-bit) versions of **DeCrackle** and **DeBess** from the [Airwindows Linux downloads](https://www.airwindows.com/) page.
3. Place `DeCrackle.so` and `DeBess.so` inside `~/.vst/`.

### Step 5: Configure boot overlay parameters
To configure the HiFiBerry hardware sound card, append the following overlay settings to the bottom of `/boot/firmware/config.txt`:
```ini
# Disable onboard audio
dtparam=audio=off

# Disable HDMI audio
dtoverlay=vc4-kms-v3d,noaudio

# Pi 5 master clock fix
force_eeprom_read=0

# Enable HiFiBerry DAC2 ADC Pro
dtoverlay=hifiberry-dacplusadcpro
```
Reboot the Pi 5 to apply:
```bash
sudo reboot
```

---

## 📦 Building the Debian Package

Groove DSP includes an automated script to build a `.deb` package.

### Step 1: Run the Package Script
From the root of the cloned `groovedsp` folder, execute:
```bash
./package_deb.sh
```
This script will:
1. Compile the Rust `svnr` plugin in release mode.
2. Structure the Debian package installation tree.
3. Write post-install scripts (including python virtual environment setup).
4. Build `groovedsp.deb`.

### Step 2: Install the Package
Install the generated `.deb` package on your system:
```bash
sudo apt install ./groovedsp.deb
```
The package automatically installs:
- Rust LADSPA plugin $\rightarrow$ `/usr/lib/ladspa/svnr.so`
- Python application $\rightarrow$ `/opt/groovedsp/`
- Isolated Python dependencies $\rightarrow$ `/opt/groovedsp/venv/`
- System-wide Systemd units for pipeline & web dashboard.

### Step 3: Enable and Start Services
Start the real-time audio pipeline:
```bash
sudo systemctl enable --now groovedsp.service
```

Start the web interface (user dashboard) system-wide:
```bash
sudo systemctl enable --now groovedsp-web.service
```

Verify that the dashboard is running by opening a web browser and going to `http://groovedsp.local:5000` (or `http://<pi-ip-address>:5000`).
