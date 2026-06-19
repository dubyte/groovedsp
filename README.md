# Groove DSP — Headless Real-Time Vinyl Restoration System

**Groove DSP** is a real-time, low-latency audio restoration system designed to run as a headless appliance on a Raspberry Pi 5. It removes pops, clicks, sibilance, and continuous surface noise from vinyl playback before it reaches your amplifier, restoring worn and damaged records in real-time.

The system is configured and monitored via a modern, dynamic web-control dashboard accessible from any phone, tablet, or browser on your local network.

---

## 📐 System Architecture

The pipeline processes analog audio from your turntable phono pre-amplifier, digitized by a high-quality ADC, runs it through low-latency digital signal processing (DSP) stages in JACK2, and outputs restored analog audio to your amplifier.

```
                  +---------------------------------------+
                  |               Turntable               |
                  +---------------------------------------+
                                      |
                                      v
                  +---------------------------------------+
                  |          Phono Pre-amplifier          |
                  +---------------------------------------+
                                      |
                                      v
         +---------------------------------------------------------+
         |     HiFiBerry DAC2 ADC Pro (3.5mm ADC Analog Input)     |
         +---------------------------------------------------------+
                                      |
                                      v
+-------------------------------------|--------------------------------------+
| Raspberry Pi 5                      v                                      |
|                                                                            |
|   +-----------------------+              +-----------------------------+   |
|   |         JACK2         | <==========> |      Carla Standalone       |   |
|   |     Audio Server      |  (JACK IPC)  |      C++ Engine Host        |   |
|   +-----------------------+              |   (via ctypes in Python)    |   |
|               ^                          +-----------------------------+   |
|               |                                         ^                  |
|               | (Dynamic JACK Routing)                  | (Dynamic OSC)    |
|               v                                         v                  |
|   +--------------------------------------------------------------------+   |
|   |                         apply_settings.py                          |   |
|   +--------------------------------------------------------------------+   |
|                                     ^                                      |
|                                     | (Writes config / Triggers apply)     |
|                                     v                                      |
|   +--------------------------------------------------------------------+   |
|   |                 run_web.py (Flask Web Dashboard)                   |   |
|   |                     Runs on http://0.0.0.0:5000                    |   |
|   +--------------------------------------------------------------------+   |
+-------------------------------------|--------------------------------------+
                                      |
                                      v
         +---------------------------------------------------------+
         |      HiFiBerry DAC2 ADC Pro (RCA DAC Analog Output)     |
         +---------------------------------------------------------+
                                      |
                                      v
                  +---------------------------------------+
                  |            Audio Amplifier            |
                  +---------------------------------------+
                                      |
                                      v
                  +---------------------------------------+
                  |               Speakers                |
                  +---------------------------------------+
```

---

## 🛠️ Hardware Requirements & Setup

- **Raspberry Pi 5** (4GB or 8GB RAM, official Active Cooler required).
- **HiFiBerry DAC2 ADC Pro HAT** (combines stereo analog line-in and line-out).
- **Official Raspberry Pi 27W USB-C Power Supply** (standard USB chargers can sag under Pi 5 real-time CPU spikes, causing audio dropouts).
- **Turntable & Pre-amp**: Turntable $\rightarrow$ Phono Pre-amplifier $\rightarrow$ 3.5mm Stereo ADC Input (on the HiFiBerry HAT).
- **Amplifier & Speakers**: RCA DAC Output (on the HiFiBerry HAT) $\rightarrow$ Audio Amplifier Input $\rightarrow$ Speakers.

> [!IMPORTANT]
> **Wiring Configuration:** The 3.5mm jack on the HiFiBerry HAT is the **analog line-in ADC input** (connect your phono pre-amplifier here using an RCA-to-3.5mm adapter). The RCA jacks on the HiFiBerry HAT are the **analog line-out DAC output** (connect these to your speaker amplifier).

---

## 📂 Project Component Guide

| Path | Description |
|:---|:---|
| [run.sh](run.sh) | The main startup orchestrator. It waits for the HiFiBerry card, configures mixer input gains, launches JACK2, starts the Carla engine host, and manages pipeline restarts. |
| [config.txt](config.txt) | Firmware settings and overlays required to disable onboard/HDMI audio and enable the HiFiBerry HAT on the Pi 5. |
| [plugins/svnr/](plugins/svnr/) | The Rust LADSPA plugin source. Implements spectral noise reduction, MCRA floor tracking, TKEO crackle scaling, and transient onset protection. |
| [backend/run_backend.py](backend/run_backend.py) | Connects to Carla's C++ DLL via Python `ctypes`, initializes the audio engine, loads VST2/LADSPA plugins, and registers the OSC parameter server. |
| [backend/apply_settings.py](backend/apply_settings.py) | Reads `config.json` and updates the active JACK routing paths and plugin parameters dynamically without interrupting audio playback. |
| [backend/run_web.py](backend/run_web.py) | Entry point to launch the Flask web server. |
| [backend/app/](backend/app/) | Reorganized Flask application containing HTTP routes (`routes.py`) and index dashboard markup (`templates/index.html`). |
| [systemd/](systemd/) | Systemd unit files to start the audio pipeline (`groovedsp.service`) and Flask dashboard (`groovedsp-web.service`) on boot with real-time process priorities. |
| [docs/mathematics.md](docs/mathematics.md) | Comprehensive breakdown of the DSP, filters, and mathematical equations. |

---

## 🚀 Installation & Setup

### 1. OS & ALSA Base Configuration
Install **Raspberry Pi OS Lite (64-bit)** to an SD card. Set up SSH and Wi-Fi, boot your Pi 5, and install the base audio dependencies:
```bash
sudo apt update && sudo apt full-upgrade -y
sudo apt install -y jackd2 libjack-jackd2-0 git cmake build-essential alsa-utils libasound2-dev python3-pip python3-venv
sudo usermod -a -G audio $USER
```
Reboot to apply the audio group privileges.

### 2. Disable Conflicting Audio Services
Disable PipeWire and PulseAudio to prevent ALSA lock conflicts with JACK2:
```bash
systemctl --user --now disable pipewire pipewire-pulse wireplumber
sudo systemctl disable pipewire pipewire-pulse wireplumber
```

### 3. Load the HiFiBerry Overlay
Append the contents of [config.txt](config.txt) to the bottom of `/boot/firmware/config.txt`. Re-boot the Pi 5, and verify that the card is detected:
```bash
aplay -l
# Should output card list showing 'sndrpihifiberry'
```

### 4. Compile Carla Standalone C++ Host
Clone and compile Carla Standalone to generate the ctypes library:
```bash
mkdir -p ~/Downloads/builds
cd ~/Downloads/builds
git clone --recursive https://github.com/falkTX/Carla.git
cd Carla
make NOOPT=true HAVE_HYLIA=false -j$(nproc)
sudo make install
```

### 5. Install Airwindows VST2 Plugins
Groove DSP relies on Airwindows VST2 plug-ins for transient pops and sibilance pre-processing. Create your VST folder, download the Linux AArch64 binaries, and copy them:
```bash
mkdir -p ~/.vst
# Download and place 'DeCrackle.so' and 'DeBess.so' into ~/.vst/
```

### 6. Build the Rust SVNR Plugin
Build and install the custom Surface Vinyl Noise Reduction (SVNR) LADSPA plugin:
```bash
cd ~/groovedsp/plugins/svnr
cargo build --release
mkdir -p ~/.ladspa
cp target/release/libsvnr.so ~/.ladspa/svnr.so
```

### 7. Deploy Virtual Environment & Services
Deploy the Flask python package dependencies:
```bash
cd ~/groovedsp
python3 -m venv groovedsp-venv
groovedsp-venv/bin/pip install Flask jack-client
```

Install and enable the systemd service configurations:
```bash
# 1. Main audio pipeline (system-level)
sudo cp systemd/groovedsp.service /etc/systemd/system/
sudo mkdir -p /etc/systemd/system/groovedsp.service.d
sudo cp systemd/groovedsp.service.d/realtime.conf /etc/systemd/system/groovedsp.service.d/
sudo systemctl daemon-reload
sudo systemctl enable --now groovedsp.service

# 2. Web interface dashboard (user-level)
mkdir -p ~/.config/systemd/user/
cp systemd/groovedsp-web.service ~/.config/systemd/user/
loginctl enable-linger $USER
systemctl --user daemon-reload
systemctl --user enable --now groovedsp-web.service
```

---

## 🎛️ Web Dashboard & Restoration Modes

Once the services are active, navigate to `http://<raspberry-pi-ip>:5000` (or `http://groovedsp.local:5000`) on any local device.

### Restoration Engine Toggle
- **ON**: Full active processing chain (DeCrackle $\rightarrow$ DeBess $\rightarrow$ SVNR $\rightarrow$ Analog Output).
- **OFF**: Direct bypass routing connecting capture ADC directly to playback DAC.

### Restoration Modes
1. **Restore (Normal)**: Complete pops, sibilance, and surface noise removal.
2. **Delta (Difference)**: Routes *only the removed noise components* to the speakers. Extremely useful for tuning the sensitivity threshold—if you hear musical content bleeding through, slide the Restoration Strength down.

### Calibration (Profiling)
Groove DSP measures the physical noise profile of your record's lead-in groove to build a subtraction blueprint:
- **Auto-calibration (Recommended)**: Lift the tonearm. Silence for 10s arms the system. Drop the needle on the lead-in groove. The system waits 0.6s for the drop thump to settle, then measures surface noise for 3s to seed the tracker.
- **Manual**: Click **Calibrate Noise Profile** on the UI while the needle is on the lead-in groove.

---

## 📦 Debian Packaging (Optional)

For deployment on Debian-based systems (like Raspberry Pi OS), you can compile the Rust plugin, package the Python code, and build a `.deb` package automatically:

```bash
# Make the build script executable and run it
chmod +x package_deb.sh
./package_deb.sh
```

This generates `groovedsp.deb` in the root of the project. You can install it on your Raspberry Pi using:

```bash
sudo apt install ./groovedsp.deb
```

The package automatically installs:
- The compiled Rust SVNR plugin to `/usr/lib/ladspa/svnr.so`.
- The Flask backend, requirements, and scripts to `/opt/groovedsp/`.
- Systemd service configurations to system-wide paths.
- Creates a Python virtual environment and installs dynamic dependencies under `/opt/groovedsp/venv` automatically on installation.

---

## 📖 Further Reading
- [DSP Mathematics & Equations](docs/mathematics.md)
- [Changelog](CHANGELOG.md)
- [Developer & Contribution Guide](CONTRIBUTING.md)
