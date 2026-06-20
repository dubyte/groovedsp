# Groove DSP — Agent Context

Real-time vinyl restoration appliance for Raspberry Pi 5. Multi-language repo: **Rust LADSPA plugin** + **Python Flask/JACK backend**.

## Project Boundaries

| Directory | Language | Purpose |
|:---|:---|:---|
| `plugins/svnr/` | Rust (edition 2024) | LADSPA DSP plugin — Ephraim-Malah MMSE noise reduction |
| `backend/` | Python 3.11+ | Flask web dashboard, JACK/Carla orchestration, OSC control |
| `systemd/` | — | Service unit files + real-time scheduling drop-in |
| `docs/` | — | DSP mathematics reference (`mathematics.md`) |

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

# run web dashboard locally
python3 backend/run_web.py   # http://0.0.0.0:5000
```

**Debian packaging**
```bash
./package_deb.sh   # generates groovedsp.deb
```

## CI Pipeline (`.github/workflows/ci.yml`)

Three jobs, all run on `ubuntu-latest`:
1. **rust-ci** — `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`
2. **python-ci** — `ruff check/format`, `py_compile`
3. **packaging-ci** — depends on both above; runs `./package_deb.sh` and uploads artifact

Triggers: push to `main` or `feature/**`, PRs to `main`.

## Critical External Dependencies (Not in Repo)

Agents must **not** assume these exist in the workspace:
- **Carla Standalone C++ host** — must be cloned and compiled separately (`~/Downloads/builds/Carla`); `run_backend.py` loads `/usr/local/lib/carla/libcarla_standalone2.so` via ctypes
- **Airwindows VST2 plugins** — `DeCrackle.so` and `DeBess.so` must be placed in `~/.vst/`
- **JACK2 audio server** — system dependency; pipeline fails hard without it
- **HiFiBerry DAC2 ADC Pro HAT** — hardware-specific; `run.sh` polls `aplay -l` for `hifiberry|sndrpihifiberry`

## Runtime Architecture & Entry Points

| File | Role |
|:---|:---|
| `run.sh` | Main orchestrator: waits for HiFiBerry card, configures ALSA mixer, starts JACK, launches `run_backend.py`, applies settings, monitors health, auto-restarts on failure |
| `backend/run_backend.py` | Carla host via ctypes: loads DeCrackle (VST2, index 0), SVNR (LADSPA, index 1), DeBess (VST2, index 2); starts OSC server; writes `osc_info.json` |
| `backend/apply_settings.py` | Reads `config.json`, dynamically re-routes JACK connections and sends OSC parameters **without stopping audio** |
| `backend/run_web.py` | Flask entry point; imports `app` from `backend/app/__init__.py` |
| `backend/app/routes.py` | HTTP routes: `/set_mode`, `/set_restoration_level`, `/learn_noise`, `/reset_defaults`, `/restart`, `/status` |

**Processing modes:** `decrackle` (full chain), `delta` (noise-only output), `pass-through` (ADC→DAC bypass).

**Signal chain:** `system:capture` → DeCrackle → DeBess → SVNR → `system:playback`

## Configuration & State (XDG-Compliant)

All runtime files live under `~/.config/groovedsp/`:
- `config.json` — user settings (mode, restoration_level, svnr_learn)
- `osc_info.json` — dynamic OSC port/client name written by `run_backend.py`
- `svnr_status.json` — live DSP metrics written by Rust plugin (CII, MCRA state)
- `svnr_fingerprint.bin` — noise profile learned from lead-in groove
- `captures/` — 5-second WAV captures from `capture_audio.py`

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
- `run.sh` sets PGA input gain to **-12dB** to keep ADC levels in DeCrackle's active range
- Real-time scheduling drop-in (`systemd/groovedsp.service.d/realtime.conf`): `LimitRTPRIO=95`, `LimitMEMLOCK=infinity`, `LimitNICE=-20`

## Rust Plugin Notes

- `plugins/svnr/Cargo.toml`: `crate-type = ["cdylib"]`, depends on `rustfft`, `libc`, `directories`
- Large precalculated LUT (`M_V_LUT`) for confluent hypergeometric function; do not regenerate casually
- `#![allow(...)]` block at top of `lib.rs` suppresses many clippy lints intentionally for DSP math clarity
- Real-time safe: DSP audio loop uses lock-free atomic variables (`std::sync::atomic`) for status reporting to avoid priority inversion and audio dropouts
- When modifying DSP routines, add concise comments explaining the physical/mathematical principle

## Packaging

- `package_deb.sh` compiles the Rust plugin, stages a Debian tree, and builds `groovedsp.deb`
- Package installs to `/opt/groovedsp/` with a dedicated venv at `/opt/groovedsp/venv/`
- Post-install creates `groovedsp` system user and installs systemd units
- `.deb` is architecture `arm64` even though CI builds on `ubuntu-latest` (x86_64 runner); the script only validates the build process, it does not cross-compile

## Gotchas

- `backend/run_backend.py` adds `~/Downloads/builds/Carla/source/frontend` to `sys.path` to import `carla_backend` — this path is hardcoded for the developer's local Carla build
- `apply_settings.py` caches the current mode and only disconnects/re-routes JACK connections when the mode actually changes; adjusting sliders is seamless without audio interruption
- `run_backend.py` auto-resets `svnr_learn` to 0.0 in `config.json` when the plugin signals learning is complete
- `capture_audio.py` requires an active JACK server with `SVNR:Output Left` port visible
- `play_chime.py` uses raw `ctypes.CDLL("libjack.so.0")` — no `jack-client` Python package
