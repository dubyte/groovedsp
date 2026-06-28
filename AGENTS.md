# Groove DSP — Agent Context

Real-time vinyl restoration appliance for Raspberry Pi 5. Multi-language repo: **Rust LADSPA plugin** + **Python Flask/JACK backend**.

## Project Boundaries

| Directory | Language | Purpose |
|:---|:---|:---|
| `plugins/svnr/` | Rust (edition 2024) | LADSPA DSP plugin — Ephraim-Malah MMSE noise reduction, IMCRA, WLP |
| `backend/` | Python 3.11+ | Flask web dashboard, JACK/Carla orchestration, OSC control, capture/analysis tools |
| `systemd/` | — | Service unit files + real-time scheduling drop-in |
| `scripts/` | Bash | Carla cross-compilation for .deb bundling |
| `docs/` | — | DSP mathematics reference (`mathematics.md`) |
| `.ai/skills/` | Markdown | Reusable AI agent skills (tuning-lab, etc.) |
| `.github/workflows/` | YAML | CI pipeline (Rust, Python, packaging, ARM64 smoke test) |

## Exact Developer Commands

**Rust (in `plugins/svnr/`)**

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test --verbose
cargo build --release   # output: target/release/libsvnr.so -> copy to ~/.ladspa/svnr.so
```

**Python (repo root)**

```bash
# lint / format
ruff check backend/
ruff format --check backend/

# compile check
python -m py_compile backend/*.py backend/app/*.py

# run web dashboard locally (production WSGI via waitress)
python3 backend/run_web.py   # http://0.0.0.0:5000
```

**Deployment**

```bash
./deploy.sh                           # sync → compile on Pi → install → restart
./deploy.sh pi@vinyl.local            # custom SSH host
./deploy.sh pi@vinyl.local groovedsp:groovedsp  # custom service user
```

**Debian packaging**

```bash
./package_deb.sh   # cross-compiles Rust + Carla, builds groovedsp.deb
```

## CI Pipeline (`.github/workflows/ci.yml`)

Three jobs, all run on `ubuntu-latest`:

1. **rust-ci** — `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`
2. **python-ci** — `ruff check/format`, `py_compile`
3. **packaging-ci** — depends on both above; runs `./package_deb.sh` and uploads artifact

Triggers: push to `main` or `feature/**`, PRs to `main`.

## Critical External Dependencies (Not in Repo)

Agents must **not** assume these exist in the workspace:

- **Carla Standalone C++ host** — checked by `deploy.sh` on the Pi; if missing, offers to clone and build into `~/Downloads/builds/Carla`. `run_backend.py` tries bundled path (`/opt/groovedsp/lib/`) first, then falls back to `/usr/local/lib/carla/`. Cross-compiled for `.deb` via `scripts/build_carla.sh`.
- **JACK2 audio server** — system dependency; pipeline fails hard without it
- **HiFiBerry DAC2 ADC Pro HAT** — hardware-specific; `run.sh` polls `aplay -l` for `hifiberry|sndrpihifiberry`

## Runtime Architecture & Entry Points

| File | Role |
|:---|:---|
| `run.sh` | Main orchestrator: waits for HiFiBerry card, configures PGA gain (via `pga_gain_db`) and ADC capture volume, starts JACK, launches `run_backend.py`, applies settings, monitors health + XRUNs, auto-restarts on failure |
| `backend/run_backend.py` | Carla host via ctypes: loads SVNR (LADSPA, index 0); starts OSC server; writes `osc_info.json`. Tries bundled Carla lib first, falls back to system path. |
| `backend/apply_settings.py` | Reads `config.json`, dynamically re-routes JACK connections and sends OSC parameters **without stopping audio**. Maps `restoration_level` to click, crackle, strength, floor. |
| `backend/run_web.py` | Flask entry point; production WSGI via `waitress`. |
| `backend/app/routes.py` | HTTP routes: `/set_mode`, `/set_restoration_level`, `/learn_noise`, `/reset_defaults`, `/restart`, `/status`, `/capture_snapshot` |
| `backend/capture_session.py` | Dual‑channel JACK capture for data‑driven tuning (60s stereo WAV, timestamps, metadata). |
| `backend/analyze_captures.py` | Offline analysis: 11 metrics, spectrograms, Markdown reports. Requires numpy, scipy, matplotlib. |
| `backend/snapshot.py` | Lightweight `take_snapshot()` for the `/capture_snapshot` web endpoint. |
| `deploy.sh` | One‑command dev‑to‑Pi deployment: rsync → compile on Pi → install → systemd restart. |

**Processing modes:** `decrackle` (full chain), `pass-through` (ADC→DAC bypass).

**Signal chain:** `system:capture` → SVNR → `system:playback`

## Configuration & State (XDG-Compliant)

All runtime files live under `~/.config/groovedsp/`:

- `config.json` — user settings (mode, restoration_level, pga_gain_db, svnr_learn, svnr_click, svnr_crackle, svnr_gain, svnr_adapt)
- `osc_info.json` — dynamic OSC port/client name written by `run_backend.py`
- `svnr_status.json` — live DSP metrics written by Rust plugin (CII, MCRA state)
- `svnr_fingerprint.bin` — noise profile learned from lead-in groove
- `captures/` — WAV captures from `capture_audio.py` (flat, temporary)

Python code must use `os.path.expanduser("~/.config/groovedsp")`, not repo-local paths.

## Python Linting Quirks (`pyproject.toml`)

- Ruff target: Python 3.11, line-length 120
- Global ignores: `E402` (module-level imports not at top), `E501` (line length)
- Per-file ignores:
  - `backend/app/__init__.py` → `F401` (unused import; routes imported for side-effects)
  - `backend/run_backend.py` → `F403`, `F405` (star imports from `carla_backend`)

## Hardware-Specific Constraints

- Target platform: **Raspberry Pi 5 (ARM64)** running Raspberry Pi OS Lite 64-bit
- `config.txt` overlays **disable onboard and HDMI audio**; enable `hifiberry-dacplusadcpro`
- `force_eeprom_read=0` required for Pi 5 I2S master/slave fix
- JACK runs at **48kHz, 128-sample buffer, 2 periods**
- `run.sh` sets PGA input gain to **-12dB** (configurable via `pga_gain_db` in config.json) and **ADC Capture Volume to 0dB** to keep ADC levels in the SVNR algorithm's active range (~-18 to -12 dBFS RMS)
- Real-time scheduling drop-in (`systemd/groovedsp.service.d/realtime.conf`): `LimitRTPRIO=95`, `LimitMEMLOCK=infinity`, `LimitNICE=-20`

## Rust Plugin Notes

- `plugins/svnr/Cargo.toml`: `crate-type = ["cdylib", "rlib"]`, depends on `rustfft`, `libc`, `directories`, `rtrb`
- Large precalculated LUT (`M_V_LUT`) for confluent hypergeometric function; do not regenerate casually
- `#![allow(...)]` block at top of `lib.rs` suppresses many clippy lints intentionally for DSP math clarity
- Real-time safe: DSP audio loop uses lock-free atomic variables (`std::sync::atomic`) with `Ordering::Release`/`Ordering::Acquire` for status reporting
- NEON autovectorization: compiled with `RUSTFLAGS="-C target-cpu=cortex-a76"` in deploy.sh and package_deb.sh
- When modifying DSP routines, add concise comments explaining the physical/mathematical principle
- Key tuning constants: WLP threshold curve `12.0*(1.0-0.5*click_sense)`, `5.0*(1.0-0.5*crackle_sense)`; symmetry slope-ratio threshold `0.4` (min/max < 0.4 → asymmetric → reject); α_dd=0.92; MCRA freeze α_d=1.0; crest factor guard mixing at `0.4` for blocks with crest>7; transient MMSE kill (strength ×0.0) on spectral-flux-detected onsets. See `docs/mathematics.md` §7 for full verified stack (H2+H3+H4+H5+H12+H13).

## Validation & Tuning Workflows

Three standard procedures for verifying changes before deploying live.

### 1. Check deployed version

```bash
# On the Pi — which binary is running?
strings /usr/lib/ladspa/svnr.so | grep "SVNR.*v2"
# Returns e.g. "Surface Vinyl Noise Reduction (SVNR) v2.2.1" — must match the committed VERSION in lib.rs
```

### 2. Synthetic harness A/B (offline, reproducible)

```bash
# On the Pi, after editing lib.rs and rsyncing:
ssh dubyte@groovedsp.local
source ~/.cargo/env
cd ~/groovedsp/plugins/svnr
RUSTFLAGS="-C target-cpu=cortex-a76" cargo build --release --example reprocess
./target/release/examples/reprocess --in /tmp/gt/synth_input_clean.wav \
  --out /tmp/gt/synth_HX.wav --level 50 --learn 1
cd ~/groovedsp && PYTHONPATH=backend /opt/groovedsp/venv/bin/python3 backend/gt_score.py \
  --ref ~/.config/groovedsp/captures/ref_nearnew.wav \
  --synth-in /tmp/gt/synth_input_clean.wav --synth-out /tmp/gt/synth_HX.wav \
  --gt /tmp/gt/ground_truth_clean.json --label HX_l50
# Compare HX_l50_scorecard.json against clean_H5final_l50_scorecard.json.
# Target metric must improve AND all guards (O_sup, A_pres min, B_tilt, L_loud) must hold.
```

### 3. Real-vinyl validation (same-passage offline A/B)

```bash
# On the Pi, with vinyl playing:
# Step A: capture pass-through (raw ADC)
/opt/groovedsp/venv/bin/python3 ~/groovedsp/backend/capture_ref.py \
  --out /tmp/gt/real_passthru.wav --duration 20

# Step B: reprocess offline with current lib.rs code
cd ~/groovedsp/plugins/svnr
./target/release/examples/reprocess --in /tmp/gt/real_passthru.wav \
  --out /tmp/gt/real_processed.wav --level 50 --learn 1

# Step C: compare RMS, crackle band (2-8kHz), hiss band (8-16kHz), click density
# (use analyze_captures or an inline numpy/scipy script)
```

## Packaging

- `package_deb.sh` cross-compiles the Rust plugin and Carla for arm64, stages a Debian tree, and builds `groovedsp.deb`
- `scripts/build_carla.sh` cross-compiles Carla standalone — called by `package_deb.sh`
- `deploy.sh` is the primary dev deployment tool (native compile on Pi, rsync from laptop)
- Package installs to `/opt/groovedsp/` with bundled Carla at `/opt/groovedsp/lib/` and `/opt/groovedsp/frontend/`
- Post-install creates `groovedsp` system user and installs systemd units
- `.deb` is architecture `arm64` even though CI builds on `ubuntu-latest` (x86_64 runner)

## Gotchas

- `run_backend.py` tries bundled Carla (`/opt/groovedsp/lib/libcarla_standalone2.so`) first, then falls back to `/usr/local/lib/carla/`
- `apply_settings.py` caches the current mode and only disconnects/re-routes JACK connections when the mode actually changes; adjusting sliders is seamless without audio interruption
- `run_backend.py` auto-resets `svnr_learn` to 0.0 in `config.json` when the plugin signals learning is complete
- `capture_audio.py` requires an active JACK server with `SVNR:Output Left` port visible
- `capture_session.py` uses native jack-client `get_ports()` (no subprocess) — captures to `/tmp/groovedsp_captures/`
- `/capture_snapshot` endpoint expects `{"duration": 5}` POST body — returns instant metrics
- `play_chime.py` uses raw `ctypes.CDLL("libjack.so.0")` — no `jack-client` Python package
