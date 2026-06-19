# Changelog

All notable changes to the Groove DSP project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [0.1.0] - 2026-06-19
This is the initial open-source release of **Groove DSP**.

### Added
- **DSP Architecture**: Multi-stage audio restoration pipeline combining VST2 (transient de-clicking and sibilance reduction) with a custom Rust LADSPA plugin (surface noise subtraction).
- **Rust SVNR Plugin**: Real-time noise reduction plugin (`svnr`) using Ephraim-Malah MMSE Short-Time Spectral Amplitude (STSA) gain estimation.
- **Dynamic Noise Tracking**: Continuously tracks the noise floor using Minima Controlled Recursive Averaging (MCRA), featuring dynamic freeze parameters to protect musical notes.
- **TKEO Transient Detection**: Utilizes the Teager-Kaiser Energy Operator (TKEO) to compute a real-time Crackle Intensity Index (CII) and dynamically scale high-frequency suppression.
- **Flask Web Dashboard**: Responsive dark-glass UI with real-time status reporting (CII, MCRA, CPU performance, temperature) and restoration strength slider adjustments.
- **Dynamic Configuration (XDG-Compliant)**: Moves all runtime files, configurations, status indicators, and noise fingerprints to standard `~/.config/groovedsp/` paths.
- **Standard Project Layout**: Reorganized codebase separating standard Python package structures (`backend/app/`, `routes.py`, `templates/`) and Cargo Rust libraries (`plugins/svnr/`).
- **Systemd Boot Integration**: Service templates for launching the audio daemon (`groovedsp.service`) and the web server (`groovedsp-web.service`) with real-time CPU scheduling.
- **Documentation**: Math explanations, hardware wiring guides, and contribution guidelines.
