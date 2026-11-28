#!/usr/bin/env python3
"""Synthetic-defect generator for the Groove DSP review-loop ground-truth harness (§6).

Takes a clean reference WAV (a near-new-record capture, or a synthetic music-like
signal), prepends a 3 s clean lead-in of groove hiss (the --learn target), then
injects vinyl-realistic defects with deterministic indices, and writes:

  * synth_input.wav   — the corrupted signal the harness reprocesses
  * ground_truth.json — every injected defect + clean/pause/transient annotations

Defect classes match real vinyl (per [VINYL]): dust clicks (1-3 sample impulses),
pops (broadband decaying bursts), scratches (decaying oscillatory bursts spanning
10^2-10^3+ samples — exactly what the doc's TKEO + cubic-repair is meant to splice),
groove hiss (colored noise floor), background drift.

Usage:
  python3 synth_defects.py --ref clean.wav --out synth_input.wav --gt ground_truth.json --seed 42
"""

import argparse
import json

import numpy as np

SR = 48000
LEAD_IN_S = 3.0
# RMS level (dBFS) of shaped surface hiss (high-pass +6 dB/oct emphasis above ~1 kHz).
HISS_LEVEL_DB = -48.0


def load_ref(path):
    import wave
    import struct

    with wave.open(path, "rb") as w:
        nch, sw, sr, n = w.getnchannels(), w.getsampwidth(), w.getframerate(), w.getnframes()
        assert sr == SR, f"harness is 48kHz-only; got {sr}"
        raw = w.readframes(n)
    if sw == 2:
        data = np.array(struct.unpack(f"<{n * nch}h", raw), dtype=np.float32) / 32768.0
    elif sw == 4:
        data = np.array(struct.unpack(f"<{n * nch}i", raw), dtype=np.float32) / 2147483648.0
    else:
        raise ValueError(f"unsupported sample width: {sw}")
    data = data.reshape(n, nch)
    return data.T  # (ch, n)


def colored_hiss(n, sr, level_db, rng):
    from scipy.signal import lfilter

    white = rng.standard_normal(n).astype(np.float64)
    # First-order high-pass shelf H(z) = (1 - 0.95 z^-1) / (1 - 0.50 z^-1):
    # -20 dB at DC, ~+5 dB/oct upward tilt across 500 Hz - 8 kHz, flat air band.
    y = lfilter([1.0, -0.95], [1.0, -0.50], white).astype(np.float32)
    y -= y.mean()
    # Normalize by RMS (not peak) so lead-in and music hiss share identical PSD regardless of length.
    rms = float(np.sqrt(np.mean(y**2)) + 1e-12)
    return (y / rms) * (10.0 ** (level_db / 20.0))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ref", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--gt", required=True)
    ap.add_argument("--seed", type=int, default=42)
    ap.add_argument("--music-s", type=float, default=30.0, help="target music length")
    args = ap.parse_args()

    # Trust boundary: validate CLI inputs once (clear errors instead of a traceback), then
    # every later int()/float() is over already-bounded numpy values and cannot throw.
    import os

    if not os.path.isfile(args.ref):
        ap.error(f"--ref not found: {args.ref}")
    if args.music_s <= 0:
        ap.error(f"--music-s must be > 0, got {args.music_s}")
    if args.seed < 0:
        ap.error(f"--seed must be >= 0, got {args.seed}")

    rng = np.random.default_rng(args.seed)
    ref = load_ref(args.ref)  # (ch, n)
    ch = ref.shape[0]

    # Extend/trim the reference to the requested music length (loop if short).
    need = int(args.music_s * SR)
    if ref.shape[1] < need:
        reps = -(-need // ref.shape[1])
        ref = np.tile(ref, (1, reps))
    music = ref[:, :need].copy()

    lead_n = int(LEAD_IN_S * SR)
    lead = np.stack([colored_hiss(lead_n, SR, HISS_LEVEL_DB, rng) for _ in range(ch)])
    # ponytail: groove hiss continues under the music at the same level.
    hiss = np.stack([colored_hiss(need, SR, HISS_LEVEL_DB, rng) for _ in range(ch)])

    synth_music = music + hiss
    # Carve inter-track pauses (hiss-only) BEFORE injecting clicks/pops/scratches
    # so defects outside pauses are never silently overwritten while still listed in gt.
    pauses = [[int(0.30 * need), int(0.33 * need)], [int(0.66 * need), int(0.69 * need)]]
    pause_mask = np.zeros(need, dtype=bool)
    for ps, pe in pauses:
        synth_music[:, ps:pe] = hiss[:, ps:pe]
        pause_mask[max(0, ps - 512) : min(need, pe + 512)] = True

    defects = []
    clicks = []

    # --- dust clicks: 8-20 sample decaying impulses across amplitude buckets ---
    # Real vinyl dust clicks ring through the stylus cantilever (160-420 µs,
    # resonant peak 4-10 kHz). Narrow 1-8 sample rectangular impulses have
    # flat spectra invisible to MMSE. Decaying exponential envelope adds
    # spectral structure that MMSE+MCRA should recognize as suppressible.
    n_clicks = 60
    # keep clicks away from the very start/end of the music region and outside pauses
    valid_click_idx = np.flatnonzero(~pause_mask[1000 : need - 1000]) + 1000
    idx_pool = rng.choice(valid_click_idx, size=n_clicks, replace=False)
    buckets = [("loud", -3.0), ("med", -9.0), ("quiet", -18.0), ("faint", -27.0)]
    for j, ci in enumerate(idx_pool):
        bname, db = buckets[j % len(buckets)]
        amp = 10.0 ** (db / 20.0)
        width = int(rng.integers(8, 21))  # 8-20 samples (160-420 µs @ 48k)
        env = np.exp(-np.arange(width) / (width * 0.25)).astype(np.float32)
        for k in range(width):
            synth_music[:, ci + k] += amp * env[k]
        defects.append(
            {
                "type": "dust",
                "start": int(ci),
                "end": int(ci + width),
                "amplitude_db": db,
                "bucket": bname,
                "width": width,
            }
        )
        clicks.append(int(ci))

    # --- pops: broadband decaying bursts ---
    n_pops = 8
    for j in range(n_pops):
        ci = int(rng.integers(2000, need - 4000))
        dur = int(rng.integers(50, 250))
        decay = np.exp(-np.arange(dur) / (dur * 0.2)).astype(np.float32)
        burst = (rng.standard_normal((ch, dur)) * decay).astype(np.float32)
        amp = 10.0 ** (rng.uniform(-12.0, -3.0) / 20.0)
        synth_music[:, ci : ci + dur] += amp * burst
        defects.append(
            {"type": "pop", "start": ci, "end": ci + dur, "amplitude_db": float(20 * np.log10(amp)), "duration": dur}
        )

    # --- scratches: decaying oscillatory bursts (10^2-10^3+ samples) ---
    n_scr = 4
    for j in range(n_scr):
        ci = int(rng.integers(4000, need - 6000))
        dur = int(rng.integers(200, 3000))
        f = float(rng.uniform(1.5e3, 5.5e3))
        tt = np.arange(dur) / SR
        decay = np.exp(-tt / (dur / SR * 0.15)).astype(np.float32)
        ring = np.cos(2 * np.pi * f * tt).astype(np.float32) * decay
        amp = 10.0 ** (rng.uniform(-6.0, -3.0) / 20.0)
        # ponytail: mono scratch on one channel is more vinyl-realistic than stereo.
        c = int(rng.integers(ch))
        synth_music[c, ci : ci + dur] += amp * ring
        defects.append(
            {
                "type": "scratch",
                "start": ci,
                "end": ci + dur,
                "freq_hz": f,
                "amplitude_db": float(20 * np.log10(amp)),
                "duration": dur,
                "channel": c,
            }
        )

    # --- background drift: ±1 dB slow gain wander (applied outside hiss-only pauses) ---
    drift_n = need
    drift_phase = rng.uniform(0, 2 * np.pi)
    drift = 1.0 + 0.12 * np.sin(2 * np.pi * (np.arange(drift_n) / SR) * 0.05 + drift_phase)
    synth_music = synth_music * drift.astype(np.float32)
    for ps, pe in pauses:
        synth_music[:, ps:pe] = hiss[:, ps:pe]

    # --- transient onsets from the reference itself (for A_pres) ---
    ref_mono = music.mean(axis=0)
    env = np.abs(ref_mono)
    h = np.percentile(env, 92)
    min_gap = int(SR * 0.05)
    from scipy.signal import find_peaks

    peaks, _ = find_peaks(env, height=h, distance=min_gap)
    transient_onsets = [int(p) for p in peaks[:64]]

    # clean_regions = music frames not within ±64 of any defect (for O_sup / M_noise)
    bad = np.zeros(need, dtype=bool)
    for d in defects:
        lo = max(0, d["start"] - 64)
        hi = min(need, d["end"] + 64)
        bad[lo:hi] = True
    clean_regions = []
    k = 0
    while k < need:
        if not bad[k]:
            s = k
            while k < need and not bad[k]:
                k += 1
            if k - s >= SR // 2:  # at least 0.5 s clean
                clean_regions.append([s, k])
        else:
            k += 1

    gt = {
        "sample_rate": SR,
        "music_offset_samples": lead_n,
        "hiss_level_db": HISS_LEVEL_DB,
        "n_defects": len(defects),
        "clicks": clicks,
        "defects": defects,
        "pauses": pauses,
        "clean_regions": clean_regions,
        "transient_onsets": transient_onsets,
    }

    # write synth_input.wav (16-bit stereo; mono duplicated). Prepend the clean
    # lead-in so the harness can --learn the noise profile before the music/defects
    # start — ground-truth indices stay relative to the music region (music_offset).
    import wave

    full = np.concatenate([lead, synth_music], axis=1)  # (ch, lead_n + need)
    out = full
    n_out = out.shape[1]
    with wave.open(args.out, "w") as w:
        w.setnchannels(max(ch, 2))
        w.setsampwidth(2)
        w.setframerate(SR)
        pcm = np.empty((max(ch, 2), n_out), dtype=np.float32)
        for c in range(max(ch, 2)):
            pcm[c] = out[c] if c < out.shape[0] else out[0]
        inter = pcm.T.reshape(-1)
        inter = np.clip(inter, -1.0, 1.0)
        w.writeframes((inter * 32767.0).astype("<i2").tobytes())

    with open(args.gt, "w") as f:
        json.dump(gt, f, indent=2)
    print(
        f"wrote {args.out} ({n_out} frames, {len(gt['clicks'])} clicks, "
        f"{sum(1 for d in defects if d['type'] == 'scratch')} scratches, "
        f"{len(pauses)} pauses, {len(transient_onsets)} transients)"
    )
    print(f"wrote {args.gt}")


if __name__ == "__main__":
    main()
