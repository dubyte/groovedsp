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

### Shopping List

- **Raspberry Pi 5** (4GB or 8GB RAM) + official Active Cooler
- **Official Raspberry Pi 27W USB‑C Power Supply** (standard chargers sag under real‑time CPU spikes)
- **HiFiBerry DAC2 ADC Pro HAT** (stereo analog line‑in + line‑out)
- **RCA‑to‑3.5mm stereo cable** (phono pre‑amp → HiFiBerry ADC input)
- **Turntable + Phono Pre‑amplifier**
- **Amplifier + Speakers**

> [!TIP]
> **Recommended Pre‑amp: iFi Zen Phono 3.** Its balanced XLR output can be adapted to RCA, and paired with a passive RCA switch it provides an **ultimate hardware bypass** — flip the switch to hear the raw vinyl without any DSP in the path.

### Before You Start

1. Flash **Raspberry Pi OS Lite (64‑bit)** to a microSD card using Raspberry Pi Imager.
2. In Imager settings: enable SSH, set hostname (e.g. `groovedsp.local`), set username/password.
3. Mount the HiFiBerry HAT on the Pi 5 GPIO header.
4. Connect cabling: turntable → phono pre‑amp → RCA‑to‑3.5mm → HiFiBerry ADC input (3.5mm jack).
5. Connect: HiFiBerry DAC output (RCA) → amplifier → speakers.
6. Power on the Pi and connect via Ethernet or Wi‑Fi.

> [!IMPORTANT]
> The 3.5mm jack is **analog line‑in** (ADC). The RCA jacks are **analog line‑out** (DAC).

---

## 📂 Project Component Guide

| Path | Description |
|:---|:---|
| [run.sh](run.sh) | The main startup orchestrator. Waits for the HiFiBerry card, configures PGA gain and ADC capture volume, launches JACK2, starts the Carla engine host with the SVNR LADSPA plugin, and manages health monitoring and auto‑restart. |
| [deploy.sh](deploy.sh) | One‑command dev‑to‑Pi deployment. Syncs code, compiles natively on the Pi, installs systemd services, restarts the pipeline. |
| [config.txt](config.txt) | Firmware settings and overlays required to disable onboard/HDMI audio and enable the HiFiBerry HAT on the Pi 5. |
| [plugins/svnr/](plugins/svnr/) | The Rust LADSPA plugin source. Single unified engine: time‑domain WLP click detection with kurtosis‑gated linear prediction + symmetry‑based transient rejection + Janssen gap interpolation, frequency‑domain Ephraim‑Malah MMSE noise reduction with IMCRA continuous SPP tracking, silence gating, and continuous frequency shelves — all in one real‑time plugin. |
| [backend/run_backend.py](backend/run_backend.py) | Connects to Carla's C++ shared library via Python `ctypes`, initializes the JACK audio engine, loads the SVNR LADSPA plugin, and registers the OSC parameter server for live control. |
| [backend/apply_settings.py](backend/apply_settings.py) | Reads `config.json` and updates active JACK routing and plugin parameters dynamically without interrupting audio. |
| [backend/run_web.py](backend/run_web.py) | Entry point to launch the Flask web server (production WSGI via waitress). |
| [backend/app/](backend/app/) | Flask application with HTTP routes (`routes.py`), real‑time status, snapshot capture, and dashboard UI. |
| [backend/capture_session.py](backend/capture_session.py) | Dual‑channel JACK capture tool for data‑driven tuning (60s stereo WAV). |
| [backend/analyze_captures.py](backend/analyze_captures.py) | Offline analysis toolkit: 11 metrics, spectrograms, Markdown reports. |
| [backend/snapshot.py](backend/snapshot.py) | Lightweight `take_snapshot()` function powering the `/capture_snapshot` web endpoint. |
| [systemd/](systemd/) | Systemd unit files to start the audio pipeline (`groovedsp.service`) and web dashboard (`groovedsp-web.service`) on boot with real‑time process priorities. |
| [docs/mathematics.md](docs/mathematics.md) | Comprehensive breakdown of the DSP algorithms and mathematical foundations. |
| [.ai/skills/tuning-lab/](.ai/skills/tuning-lab/SKILL.md) | Skill: data‑driven DSP tuning workflow — capture real vinyl, analyse with 11 metrics, adjust parameters. |

---

## 🚀 Quick Start (One-Click Installer)

The easiest way to turn a fresh Raspberry Pi 5 into a Groove DSP appliance is to use the automated installer script.

Connect to your Raspberry Pi via SSH and run this single command:

```bash
curl -sSL https://raw.githubusercontent.com/dubyte/groovedsp/v2.1.1/install.sh | sudo bash
```

**What this script does:**

1. Checks for the HiFiBerry HAT and warns if not present.
2. Installs system dependencies and the Carla standalone JACK host.
3. Configures `/boot/firmware/config.txt` with the HiFiBerry overlay.
4. Downloads and installs the latest Groove DSP release.
5. Enables systemd services to auto‑start on boot.

Once the script finishes, **reboot your Raspberry Pi:**

```bash
sudo reboot
```

After reboot, open `http://groovedsp.local:5000` in a browser — the dashboard should be live.
Verify from the terminal: `curl http://localhost:5000/status`.

---

## 🎛️ Web Dashboard & Restoration Control

Once the services are active, navigate to `http://<raspberry-pi-ip>:5000` (or `http://groovedsp.local:5000`) on any local device.

The engine is controlled by a single **Cleaning Strength** slider (0‑100%). No separate profiles or multi‑stage menus. Processing happens in both domains simultaneously — time‑domain click repair and frequency‑domain noise reduction in one pass.

### Restoration Engine Toggle

- **Decrackle (ON)**: Full SVNR processing chain — WLP click repair, Ephraim‑Malah noise reduction, silence gating.
- **Pass‑through (OFF)**: Direct bypass routing — ADC capture connected straight to DAC playback, zero processing.

### Advanced Tuning

- **Learn Surface Noise**: Drop the needle on a silent lead‑in groove and click this button. The SVNR engine captures a noise profile and surgically subtracts it from the music.
- **Snapshot** (`/capture_snapshot`): Instant 5‑second metrics (RMS, crest factor, noise reduction) for quick slider checks.
- **Tuning Lab**: Use `capture_session.py` + `analyze_captures.py` for data‑driven tuning with real vinyl. See `.ai/skills/tuning-lab/SKILL.md`.

### Verified Sweet Spots

| Level | Use case |
|-------|----------|
| **50** | Everyday listening — safe for clean/medium vinyl, preserves dynamics. Verified on synthetic harness + real vinyl (bad + worst discs). 6-tuning stack deployed (H2+H3+H4+H5+H12+H13). |
| **85** | Damaged records — handles crackle without crushing punch |
| **100** | Extreme wear — strong noise reduction, some high‑end trade‑off |
| **0 / pass‑through** | True bypass — zero processing |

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
