# Changelog

All notable changes to the Groove DSP project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [2.0.2] - 2026-06-26
### Changed
- **UI/Help Update**: Cleaned up the web dashboard Help Modal to accurately describe the V2 SVNR processing and removed stale references to V1 "Stage 1 & 2" and "Restoration Profiles" menus.

## [2.0.1] - 2026-06-26
### Changed
- **Documentation**: Completely rewrote `docs/mathematics.md` to mathematically reflect the new V2 architecture, detailing IMCRA, TKEO Cubic Repair, and COLA windowing math.

## [2.0.0] - 2026-06-26
This is a massive architecture overhaul that replaces the multi-stage Python pipeline with a single, highly optimized Rust LADSPA plugin.

### Added
- **V2 Architecture**: A unified Rust LADSPA plugin (`svnr`) that handles both transient de-clicking and surface noise reduction simultaneously.
- **Improved MCRA (IMCRA)**: Upgraded from binary MCRA to continuous Signal Presence Probability (SPP) for smoother background noise tracking.
- **Advanced TKEO Click Detection**: Rewrote TKEO to compute on the first derivative (HPF) of the signal using True Variance, unlocking massive improvements in crackle detection accuracy without false positives on loud treble.
- **Gap-Spanning Cubic Repair**: Instantaneously cuts out crackles and replaces them using Cubic Hermite Interpolation to prevent derivative discontinuities.
- **Dynamic Silence Gating**: Introduced a fast-attack slow-release `env_rms` envelope that tracks track-gaps and completely silences inter-track hiss via downward expansion.
- **Continuous Frequency Shelves**: Applied `smooth_step` interpolation to frequency shelves to protect sub-bass slam and high-end air shimmer without abrupt cutoffs.
- **UI Simplification**: Replaced complex multi-node profiles with a single, macro-mapped "Cleaning Strength" slider.
- **Deployment Polish**: Added `dev-sync.sh` for remote hardware live-testing, configurable `AUDIO_CARD_PATTERN`, and `package_deb.sh` for automated cross-compilation of `.deb` packages to ARM64.

### Fixed
- **Stability**: Hardened the DSP pipeline with total NaN immunity using `.max().min()` bounds.
- **COLA Windowing**: Fixed the `sqrt-Hann` denominator to preserve perfect constant overlap-add characteristics.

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
