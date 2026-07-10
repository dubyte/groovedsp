# Changelog

All notable changes to the Groove DSP project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [2.2.1] - 2026-06-28

### Fixed

- **LADSPA label regression** — `svnr_v2.2.0` label changed JACK port names to
  `svnr_v2.2.0:Input`, breaking `run.sh` port detection. Reverted label to `svnr`;
  version now only in `name` field for display.

## [2.2.0] - 2026-06-28

### Added

- **Synthetic defect harness** — offline `reprocess` example + `synth_defects.py` defect
  generator + `gt_score.py` 8-metric scorecard. Enables deterministic, reproducible A/B
  testing of DSP changes without live vinyl.
- **Validation & tuning workflows** — three standard procedures documented in AGENTS.md:
  version check (`strings /usr/lib/ladspa/svnr.so | grep svnr_v`), synthetic harness A/B,
  same-passage real-vinyl offline validation.
- **Version embedding** — `VERSION` const in `lib.rs` embedded in LADSPA descriptor label
  (`svnr_v2.2.0`) and name. Detectable at runtime from the binary.
- **Worst-disc validation** — real-vinyl test on severely damaged record confirmed 69%
  click density reduction and 40% hiss band reduction with flat RMS.

### Changed

- **6-parameter verified tuning stack** (H2+H3+H4+H5+H12+H13), each measured against
  synthetic harness and real vinyl:
  - **H2**: TKEO half-sensitivity curve — B_tilt guard restored (−1.93→−1.25 PASS)
  - **H3**: Crest-factor guard (crest>7, 40% blend) — onset smear halved
  - **H4**: CII dampening on musical transients (20% feed) — treble preservation improved
  - **H5**: MCRA noise tracker hard freeze (α_d=1.0) — prevents sustained-note absorption
  - **H12**: DD α_dd 0.98→0.92 — 4× faster transient tracking, B_tilt major win (−1.56→−1.11)
  - **H13**: Kill MMSE on transient frames — A_pres min +8% (0.78→0.84), B_tilt −1.11→−0.85
- **Synthetic click model** — widened from 1-3 to 4-8 sample decaying-envelope impulses
  for more realistic vinyl click physics (still a harness limitation; real-vinyl measurement
  is authoritative).
- **Tuning ledger** (`.ai/tuning_ledger.md`) — persistent session state with hypothesis
  queue, how-to-continue block, and per-metric guard targets.
- **CI** — removed duplicate trigger on feature branches (push + PR now single run).
- **Docs** — `mathematics.md` §2-§7 fully synced with v2.2.0 code (DD ξ formula, SPP algorithm,
  frequency shelves, verified tuning stack). AGENTS.md added validation workflows.

### Fixed

- **Clippy lint** — `needless_range_loop` in `reprocess.rs` (CI: `--all-targets -D warnings`).

### Killed (11 hypotheses reverted)

- H1: gain floor clamp (inert), H6: dilation wider (musicality regression),
  H7: click-frame MMSE attenuation (30% music loss),
  H8/H9/H10: per-bin click suppression (O_sup regression, R_click flat),
  H11: lower TKEO thresholds (B_tilt regression),
  H14: TKEO onset gate (redundant with H13).
  Decision: MMSE per-bin path exhausted; architecture spike needed for further click removal.

## [2.1.1] - 2026-06-27

### Fixed

- **Bypass dims all controls** — fine-tuning sliders, Learn Noise, and Auto-Calibrate now properly
  gray out when the engine is in pass-through mode.
- **Help modal** — added descriptions for all four fine-tuning sliders (Click Sensitivity,
  Crackle Suppression, Output Gain, Noise Adapt Rate).

### Changed

- **Cargo.toml** — crate version bumped to 2.1.0 to match project release.

## [2.1.0] - 2026-06-26

### Added

- **Data-driven DSP tuning** — 4-disc real vinyl capture session revealed TKEO threshold, gain floor,
  and crest factor issues. Three code fixes verified on clean/damaged vinyl.
- **`deploy.sh`** — one-command dev-to-Pi deployment. Syncs, compiles natively, installs systemd services.
- **`scripts/build_carla.sh`** — cross-compiles Carla standalone for aarch64, bundled in `.deb`.
- **`/capture_snapshot` endpoint** — instant 5-second metrics from the dashboard without file I/O.
- **`capture_session.py`** — extended dual-channel capture (stereo, 60s, timestamps, metadata).
- **`analyze_captures.py`** — offline analysis toolkit: 11 metrics, spectrograms, Markdown reports.
- **`uninstall.sh`** — safe removal with `--purge` option.
- **ARM64 CI smoke test** — ELF class, machine, and LADSPA symbol verification.
- **`tuning-lab` skill** — reusable data-driven DSP tuning workflow (`.ai/skills/tuning-lab/`).

### Changed

- **TKEO threshold curve** — halved sensitivity vs old linear ramp. 100% setting is now usable
  (threshold 6.0 instead of 0.12). Level 50 is the everyday sweet spot.
- **Ephraim-Malah gain floor** — lowered from 0.001 to 0.00001, allowing adaptive noise reduction
  to work at higher restoration levels.
- **Crest factor guard** — prevents TKEO repair from flattening dynamics on high-crest blocks.
- **Dashboard redesign** — responsive two-column layout (was 440px single column),
  color-graded slider track, sweet spot markers, learn confirmation modal.
- **PGA gain** — now uses `pga_gain_db` in config.json (dB values, default -12.0).
- **CARD_NUM extraction** — fixed `head -1` → `tail -1` bug that broke card detection.
- **ADC Capture Volume** — set to 0dB at startup (was -12dB, effectively muted).
- **Default config** — `svnr_click` and `svnr_crackle` aligned with piecewise curve (0.55/0.45 at level 50).
- **`run_backend.py`** — tries bundled Carla first, falls back to system path.
- **`play_chime.py`** — C major triad (C5+E5+G5) with gentle fade-in.
- **README / INSTALL.md / AGENTS.md** — updated for V2 architecture,
  prerequisite checklist, verified tuning sweet spots.
- **`docs/mathematics.md`** — IMCRA section corrected, added Section 7 (Data-Driven Tuning).

### Fixed

- **CARD_NUM extraction** — `head -1` was capturing "List of PLAYBACK Hardware Devices" header
  instead of the actual card line, causing `set -e` to kill the script on every boot.
- **ADC Capture Volume** — HiFiBerry digital capture volume was at 0 (=-12dB), blocking all
  audio from reaching JACK regardless of processing mode.
- **Inconsistent defaults** — Reset Defaults now produces the same advanced slider values
  as moving the main slider to 50%.
- **CI** — added g++-aarch64-linux-gnu for Carla cross-compilation; skip Carla build on x86_64.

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
