# tuning-lab

Data‑driven DSP tuning for Groove DSP. Capture real vinyl through the plugin
at different restoration levels, then analyse what the plugin is actually doing
to the audio — no guesswork.

## Prerequisites

- Groove DSP deployed and running on the Pi (systemd services active).
- `numpy`, `scipy`, `matplotlib` installed in the Groove DSP venv on the Pi.
- Same packages installed locally for analysis (`pip install numpy scipy matplotlib`).

## Quick Check (instant, no files)

```bash
# Snapshot: capture 5s and get instant metrics
curl -X POST http://groovedsp.local:5000/capture_snapshot \
  -H 'Content-Type: application/json' -d '{"duration": 5}'
```

Returns JSON: `raw_rms`, `processed_rms`, `reduction_db`, `crest_raw`,
`crest_processed`, `raw_peak`, `processed_peak`. Use between adjustments
to see if a slider change had any effect.

## Full Capture & Analysis

### 1. Set restoration level remotely

```bash
curl -X POST http://groovedsp.local:5000/set_restoration_level \
  -H 'Content-Type: application/json' -d '{"value": 50}'
```

### 2. Capture 60s from the turntable

```bash
ssh dubyte@groovedsp.local \
  "/opt/groovedsp/venv/bin/python /opt/groovedsp/backend/capture_session.py \
   --duration 60 --label my_test --outdir /tmp/groovedsp_captures"
```

### 3. Pull WAVs to dev machine

```bash
scp dubyte@groovedsp.local:/tmp/groovedsp_captures/my_test/raw_*.wav /tmp/captures/
scp dubyte@groovedsp.local:/tmp/groovedsp_captures/my_test/processed_*.wav /tmp/captures/
```

### 4. Analyse

```bash
cd groovedsp
source venv/bin/activate
python backend/analyze_captures.py \
  /tmp/captures/raw_*.wav /tmp/captures/processed_*.wav \
  --label my_test --outdir /tmp/captures
```

### 5. Read the report

Key metrics to compare across levels:

- **Noise floor reduction** (dB) — should increase with level on noisy vinyl
- **Crest factor delta** — should stay near 0; negative means dynamics crushed
- **Spectral centroid shift** — should stay under 300 Hz; larger drop = muffling
- **Over‑suppressed bands** — zero for clean vinyl, 1‑2 for damaged

## Tuning workflow

1. Play a reference disc (clean LP). Start at level 0 (pass‑through) as baseline.
2. Bump to 50, capture, analyse. Crest factor should gain (not lose) on clean.
3. Switch to damaged LP. Try 50, 85, 100. Find the level where noise floor
   reduction peaks without crest factor dropping below baseline.
4. Adjust DSP constants in `plugins/svnr/src/lib.rs`, deploy via `./deploy.sh`,
   repeat capture/analyse to verify.

## Files

| Tool | Purpose |
|------|---------|
| `backend/snapshot.py` | `take_snapshot()` used by `/capture_snapshot` endpoint |
| `backend/capture_session.py` | CLI for 60s stereo WAV captures |
| `backend/analyze_captures.py` | 11‑metric analysis + spectrogram + Markdown report |
| `/tmp/groovedsp_captures/` | Capture output on Pi (temporary, pulled for analysis) |
