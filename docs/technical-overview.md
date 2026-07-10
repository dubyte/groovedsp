# Groove DSP — Technical Overview

This document explains the system architecture, software components, and advanced configuration options for Groove DSP. It is intended for developers, audio engineers, and advanced users who want to understand (or modify) the system beyond the user-facing README.

---

## System Architecture

The pipeline processes analog audio from your turntable's phono pre-amplifier, digitizes it through an Analog-to-Digital Converter (ADC), runs it through low-latency Digital Signal Processing (DSP) stages in JACK2, and outputs restored analog audio via a Digital-to-Analog Converter (DAC) to your amplifier.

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

## Component Guide

| Path | Description |
|:---|:---|
| [run.sh](run.sh) | The main startup orchestrator. It waits for the HiFiBerry card, configures ALSA mixer input gains, launches JACK2, starts the Carla engine host, and manages pipeline restarts on failure |
| [config.txt](config.txt) | Firmware settings and Device Tree overlays required to disable onboard/HDMI audio and enable the HiFiBerry HAT on the Pi 5 |
| [plugins/svnr/](plugins/svnr/) | The Rust LADSPA plugin source. Implements Ephraim-Malah MMSE-STSA spectral noise reduction, Minima Controlled Recursive Averaging (MCRA) noise floor tracking, Teager-Kaiser Energy Operator (TKEO) crackle scaling, and Spectral Flux transient onset protection |
| [backend/run_backend.py](backend/run_backend.py) | Connects to Carla's C++ shared library via Python `ctypes`, initializes the audio engine, loads VST2/LADSPA plugins, and registers the OSC parameter server for real-time control |
| [backend/apply_settings.py](backend/apply_settings.py) | Reads `~/.config/groovedsp/config.json` and updates the active JACK routing paths and plugin parameters dynamically without interrupting audio playback |
| [backend/run_web.py](backend/run_web.py) | Entry point to launch the Flask web server |
| [backend/app/](backend/app/) | Flask application containing HTTP routes (`routes.py`) and the dashboard markup (`templates/index.html`) |
| [systemd/](systemd/) | Systemd unit files to start the audio pipeline (`groovedsp.service`) and Flask dashboard (`groovedsp-web.service`) on boot with real-time process priorities |
| [docs/mathematics.md](docs/mathematics.md) | Comprehensive breakdown of the DSP algorithms, filter equations, and mathematical derivations |

---

## Signal Chain

**Analog Input → ADC → JACK2 → DeCrackle (VST2) → DeBess (VST2) → SVNR (LADSPA) → DAC → Analog Output**

### Processing Stages

1. **DeCrackle** (Airwindows VST2) — A transient pre-processor that detects and suppresses sharp clicks and pops before they reach the spectral noise reducer
2. **DeBess** (Airwindows VST2) — A sibilance smoother that reduces harsh high-frequency esses and tizzy artifacts
3. **SVNR** (Custom Rust LADSPA) — The core Surface Vinyl Noise Reduction plugin. Performs Ephraim-Malah MMSE-STSA gain estimation in the frequency domain, with MCRA noise floor tracking, TKEO-based crackle intensity scaling, and spectral flux transient protection

### Routing Modes

- **decrackle** (Restoration ON): Full chain — ADC → DeCrackle → DeBess → SVNR → DAC
- **pass-through** (Restoration OFF): Bypass — ADC → DAC directly

The JACK connections are re-routed dynamically via `apply_settings.py` when the mode changes, without stopping the audio server.

---

## Glossary

| Term | Definition |
|:---|:---|
| **ADC** | Analog-to-Digital Converter. Converts analog audio signals from your turntable into digital data the Pi can process |
| **DAC** | Digital-to-Analog Converter. Converts processed digital audio back into analog signals for your amplifier |
| **JACK2** | A low-latency audio server for Linux. Manages audio routing between applications and hardware with sub-5ms latency |
| **LADSPA** | Linux Audio Developer's Simple Plugin API. A standard for audio effects plugins on Linux |
| **VST2** | Virtual Studio Technology 2.0. A widely-used plugin format originally created by Steinberg |
| **OSC** | Open Sound Control. A protocol for real-time parameter control between the web dashboard and audio plugins |
| **DSP** | Digital Signal Processing. Mathematical manipulation of audio signals in the digital domain |
| **MCRA** | Minima Controlled Recursive Averaging. A noise floor tracking algorithm that freezes updates when music is present, preventing sustained notes from being eaten |
| **TKEO** | Teager-Kaiser Energy Operator. A non-linear energy detector that identifies high-frequency crackle transients in the time domain |
| **CII** | Crackle Intensity Index. A 0.0–1.0 metric derived from TKEO that dynamically scales up noise suppression in the treble band during crackle bursts |
| **STFT** | Short-Time Fourier Transform. The frequency analysis method used by SVNR to process audio in overlapping frames |
| **MMSE-STSA** | Minimum Mean-Square Error Short-Time Spectral Amplitude. The statistical estimator that computes per-frequency gain factors to suppress noise while preserving signal |
| **COLA** | Constant Overlap-Add. A constraint on window functions that ensures perfect reconstruction when overlapping frames are summed |
| **XDG** | Cross-Desktop Group. A standard that defines where user-specific configuration files should live (e.g., `~/.config/groovedsp/`) |

---

## Advanced Tuning

### Auto-Calibrate Input Gain

Groove DSP expects a line-level input. Different phono cartridges and pre-amplifiers produce different output voltages. If the input is too hot, DeCrackle will misidentify musical transients as clicks. If too low, the noise floor tracker may not have enough signal to work with.

The auto-calibration routine:
1. Monitors the input peak level for 10 seconds while you play the loudest passage of a record
2. Computes the maximum amplitude
3. Sets the DeCrackle threshold to `peak_level * 1.2` (20% headroom)
4. Writes the calibrated value to `~/.config/groovedsp/config.json`

### Learn Surface Noise

Every turntable, stylus, and record combination produces a unique noise fingerprint. The lead-in groove (the silent spiral before track 1) is the ideal calibration source.

The learning routine:
1. Captures 5 seconds of audio from the lead-in groove
2. Computes a 513-bin spectral magnitude average using the same STFT parameters as the real-time engine
3. Writes the fingerprint to `~/.config/groovedsp/svnr_fingerprint.bin`
4. Sets `svnr_learn = true` in `config.json`; the plugin reads this on next block processing
5. The plugin auto-resets `svnr_learn` to `0.0` once learning is complete

The learned fingerprint is subtracted from the live noise floor estimate, allowing surgical noise reduction tailored to your specific setup.

---

## Debian Packaging

For deployment on Debian-based systems (like Raspberry Pi OS), the project includes an automated packaging script:

```bash
chmod +x package_deb.sh
./package_deb.sh
```

This generates `groovedsp.deb` in the project root. Install it with:

```bash
sudo apt install ./groovedsp.deb
```

The package installs:
- The compiled Rust SVNR plugin to `/usr/lib/ladspa/svnr.so`
- The Flask backend, requirements, and scripts to `/opt/groovedsp/`
- Systemd service configurations to system-wide paths
- A Python virtual environment under `/opt/groovedsp/venv` with dependencies auto-installed on first run

Note: The CI builds the `.deb` on `ubuntu-latest` (x86_64) for validation only. The actual target architecture is `arm64` (Raspberry Pi 5).

---

## Testing & CI

The project uses GitHub Actions (`.github/workflows/ci.yml`) with three jobs:

1. **rust-ci** — `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --verbose`
2. **python-ci** — `ruff check backend/`, `ruff format --check backend/`, `python -m py_compile backend/*.py backend/app/*.py`
3. **packaging-ci** — Depends on both above; runs `./package_deb.sh` and uploads the artifact

CI triggers on push to `main` or `feature/**`, and on PRs to `main`.

### Local Testing

**Rust plugin:**
```bash
cd plugins/svnr
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test --verbose
cargo build --release
```

**Python backend:**
```bash
ruff check backend/
ruff format --check backend/
python -m py_compile backend/*.py backend/app/*.py
```

**Integration test:**
Start JACK2 with a loopback device, run `backend/run_backend.py`, and verify that `SVNR:Output Left` appears in `jack_lsp`. Send OSC test commands to confirm parameter routing.

---

## Real-Time Safety

The DSP audio loop in `plugins/svnr/src/lib.rs` uses lock-free atomic variables (`std::sync::atomic`) for all status reporting. This avoids priority inversion and guarantees that the audio callback never blocks, regardless of what the web dashboard or system services are doing.

Key constraints:
- No heap allocation in the audio callback
- No mutexes, locks, or blocking I/O in the process loop
- All inter-thread communication via atomics and pre-allocated ring buffers
- FFT plans are created at initialization time, never during playback

---

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full developer setup, code style guidelines, and pull request process.

Quick summary:
- Run `cargo fmt` and `cargo clippy` before committing Rust changes
- Run `ruff check backend/` before committing Python changes
- Add concise comments explaining the physical/mathematical principle behind any DSP routine changes
- Keep all user-facing runtime paths under `~/.config/groovedsp/` (XDG-compliant)

---

## Further Reading

- **[docs/mathematics.md](docs/mathematics.md)** — DSP equations, filter coefficients, and algorithm derivations
- **[CONTRIBUTING.md](CONTRIBUTING.md)** — Developer setup and contribution guidelines
- **[CHANGELOG.md](CHANGELOG.md)** — Version history and release notes
- **[README.md](README.md)** — User-facing overview and quick start
