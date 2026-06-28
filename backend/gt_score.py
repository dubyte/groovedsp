#!/usr/bin/env python3
"""Ground-truth scorecard for the Groove DSP review loop (§8 metrics).

Given the clean reference, the corrupted synth_input, and the SVNR-reprocessed
synth_output, compute the §8 metrics exactly so both review models compute the
same number from the same bytes. Reuses analyze_captures.load_wav (extends,
does not fork). Sample alignment (input→output DSP latency) is derived here by
cross-correlating synth_output vs synth_input — it aligns on real content and is
more robust than an impulse peak-pick in the harness.

XrunBudget is NOT computed here; it comes from the offline Rust deadline test
  cargo test --release test_dsp_deadline_benchmark -- --nocapture
(see the §11.8 instructions).

Usage:
  python3 gt_score.py --ref clean.wav --synth-in synth_input.wav \
      --synth-out synth_l50.wav --gt ground_truth.json [--label l50]
"""

import argparse
import json

import numpy as np

from analyze_captures import load_wav

SR = 48000
# §8 calibration constants (starting numbers; refine against the v2.1.1 baseline).
W_CLICK = 64  # ±samples window to localize a residual click
C_CLICK_DB = 6.0  # residual if local energy > surrounding-clean median by this much
O_SUP_DB = 3.0  # music "eaten" if output suppressed this far below the reference
S_SILENT_DB = -54.0  # near-silent threshold (dBFS RMS) for M_noise frames
HOP = 512


def mono(path):
    data, sr = load_wav(path)
    return (data.mean(axis=1) if data.shape[1] >= 2 else data[:, 0]).astype(np.float32), sr


def db(x):
    return 20.0 * np.log10(np.maximum(np.abs(x), 1e-12))


def align_lag(ref_in, out):
    # lag d: out[n] ≈ ref_in[n - d]. Brute cross-correlation over a bounded search
    # is robust and offline-cheap; FFT corr would need careful same-length handling.
    dmax = 3000
    best_d, best = 0, -np.inf
    ni, no = len(ref_in), len(out)
    for d in range(0, dmax):
        if d >= no or d >= ni:
            break
        L = min(no - d, ni)  # both slices this length: out[d:d+L] vs ref_in[:L]
        c = float(np.dot(out[d : d + L], ref_in[:L]))
        if abs(c) > best:
            best = abs(c)
            best_d = d
    return best_d


def r_click(out, gt, music_off, lag):
    n = len(out)
    clicks = gt["clicks"]
    by_bucket = {b: [0, 0] for b in ("loud", "med", "quiet", "faint")}  # [residual, injected]
    residuals = []
    for k in clicks:
        io = music_off + k + lag
        lo, hi = io - W_CLICK, io + W_CLICK
        if lo < 0 or hi >= n:
            continue
        win = out[lo : hi + 1]
        # surrounding-clean median energy (skip the click window itself)
        sat_lo = max(0, io - 6 * W_CLICK)
        sat_hi = min(n, io + 6 * W_CLICK)
        sat = np.concatenate([out[sat_lo:lo], out[hi + 1 : sat_hi]])
        med = float(np.median(sat**2)) + 1e-15
        loc = float(np.max(win**2))
        is_residual = 10.0 * np.log10(loc / med) > C_CLICK_DB
        if is_residual:
            residuals.append(db(win).max())
    # bucket lookup from defects (clicks share order with defects of type dust)
    dust = [d for d in gt["defects"] if d["type"] == "dust"]
    for d, res in zip(dust, [r_click_pass(out, music_off + c + lag) for c in clicks]):
        if d["bucket"] in by_bucket:
            by_bucket[d["bucket"]][1] += 1
            if res:
                by_bucket[d["bucket"]][0] += 1
    total_inj = sum(v[1] for v in by_bucket.values())
    total_res = sum(v[0] for v in by_bucket.values())
    return {
        "residual_count": int(total_res),
        "injected_count": int(total_inj),
        "removal_pct": round(100.0 * (1.0 - total_res / max(total_inj, 1)), 1),
        "mean_residual_dbfs": round(float(np.mean(residuals)) if residuals else -120.0, 2),
        "per_bucket": {b: {"removed": v[1] - v[0], "injected": v[1]} for b, v in by_bucket.items()},
    }


def r_click_pass(out, io):
    n = len(out)
    lo, hi = io - W_CLICK, io + W_CLICK
    if lo < 0 or hi >= n:
        return False
    win = out[lo : hi + 1]
    sat_lo = max(0, io - 6 * W_CLICK)
    sat_hi = min(n, io + 6 * W_CLICK)
    sat = np.concatenate([out[sat_lo:lo], out[hi + 1 : sat_hi]])
    med = float(np.median(sat**2)) + 1e-15
    return 10.0 * np.log10(float(np.max(win**2)) / med) > C_CLICK_DB


def o_sup(out, ref, gt, music_off, lag):
    fracs, dbdrops = [], []
    for s, e in gt["clean_regions"]:
        os, oe = music_off + s + lag, music_off + e + lag
        rs, re = s, e
        if os < 0 or oe >= len(out):
            continue
        o = np.abs(out[os:oe])
        r = np.abs(ref[rs:re])
        mask = r > 1e-5
        if not np.any(mask):
            continue
        ratio_db = 20.0 * np.log10(np.maximum(o[mask], 1e-12) / r[mask])
        fracs.append(float(np.mean(ratio_db < -O_SUP_DB)))
        dbdrops.append(float(np.mean(ratio_db)))
    return {
        "eaten_fraction": round(float(np.mean(fracs)) if fracs else 0.0, 3),
        "mean_suppression_db": round(float(np.mean(dbdrops)) if dbdrops else 0.0, 2),
    }


def m_noise(out, ref, gt, music_off, lag):
    # near-silent clean frames (ref RMS < S dBFS): hop=HOP, variance of output energy frame-to-frame
    nframes = len(ref) // HOP
    energies = []
    quiet_mask = []
    for f in range(nframes):
        rs = f * HOP
        rrms = db(np.sqrt(np.mean(ref[rs : rs + HOP] ** 2) + 1e-15))
        quiet_mask.append(rrms < S_SILENT_DB)
        os = music_off + rs + lag
        if os + HOP <= len(out):
            energies.append(float(np.mean(out[os : os + HOP] ** 2)))
        else:
            energies.append(0.0)
    energies = np.array(energies)
    qm = np.array(quiet_mask)
    if qm.sum() < 2:
        return {"variance": 0.0, "quiet_frames": int(qm.sum())}
    e_q = energies[qm]
    var = float(np.var(np.log10(np.maximum(e_q, 1e-15))))
    return {"variance": round(var, 5), "quiet_frames": int(qm.sum())}


def a_pres(out, inp, gt, music_off, lag):
    ratios = []

    def slope(x, c):
        if c - 32 < 0 or c + 32 >= len(x):
            return None
        seg = np.abs(x[c - 32 : c + 32])
        pk = int(np.argmax(seg))
        if pk == 0:
            return None  # no pre-peak rise to measure
        pre = float(np.mean(seg[:pk]))
        post = float(np.mean(seg[pk:]))
        if pre <= 0:
            return None
        return post / pre

    for k in gt["transient_onsets"]:
        io = music_off + k + lag
        ii = music_off + k  # synth_input shares ground truth's time base
        sl_in = slope(inp, ii)
        sl_out = slope(out, io)
        if sl_in and sl_out:
            ratios.append(sl_out / sl_in)
    return {
        "mean_ratio": round(float(np.mean(ratios)) if ratios else 0.0, 3),
        "min_ratio": round(float(np.min(ratios)) if ratios else 0.0, 3),
        "n_onsets": len(ratios),
        # §8: A_pres guard is >=0.90 MINIMUM (a low min_ratio = one onset half-smeared).
        "guard_ge_090_min": bool((np.min(ratios) >= 0.90) if ratios else False),
    }


def b_tilt(out, ref, sr):
    # 1/3-octave long-term energy ratio out/ref, linear slope dB/oct in 2-8kHz band
    n = min(len(out), len(ref))
    of = np.abs(np.fft.rfft(out[:n])) / n
    rf = np.abs(np.fft.rfft(ref[:n])) / n
    freqs = np.fft.rfftfreq(n, 1 / sr)
    # 1/3-octave centers 20-16000
    centers = 63 * (2 ** (np.arange(0, 27) / 3.0))
    fmid, ratio = [], []
    for c in centers:
        lo, hi = c / 2 ** (1 / 6), c * 2 ** (1 / 6)
        m = (freqs >= lo) & (freqs < hi)
        if m.any() and rf[m].max() > 1e-15:
            fmid.append(float(c))
            ratio.append(float(20 * np.log10(of[m].sum() / rf[m].sum())))
    fmid = np.array(fmid)
    ratio = np.array(ratio)
    band = (fmid >= 2000) & (fmid <= 8000)
    slope = float(np.polyfit(np.log2(fmid[band] / 1000), ratio[band], 1)[0]) if band.sum() >= 3 else 0.0
    return {"tilt_slope_db_oct_2_8k": round(slope, 3), "guard_small": bool(abs(slope) < 1.5)}


def h_gate(out, inp, gt, music_off, lag):
    drops = []
    attacks = []
    n = len(out)
    for ps, pe in gt["pauses"]:
        os, oe = music_off + ps + lag, music_off + pe + lag
        is_, ie_ = music_off + ps, music_off + pe
        if oe >= n or ie_ >= len(inp):
            continue
        o_rms = np.sqrt(np.mean(out[os:oe] ** 2) + 1e-15)
        i_rms = np.sqrt(np.mean(inp[is_:ie_] ** 2) + 1e-15)
        drop = 20 * np.log10(np.maximum(i_rms, 1e-15) / np.maximum(o_rms, 1e-15))
        drops.append(float(drop))
        # attack: samples from pause start to first -6dB crossing of input→output gap
        win = np.abs(out[os : os + int(SR * 0.5)])
        thr = np.maximum(o_rms, 1e-15) * 2  # ~6 dB above steady gate level
        idx = np.argmax(win < thr) if (win < thr).any() else len(win)
        attacks.append(float(idx / SR * 1000.0))
    return {
        "hiss_drop_db": round(float(np.mean(drops)) if drops else 0.0, 2),
        "gate_attack_ms": round(float(np.mean(attacks)) if attacks else 0.0, 1),
        "n_pauses": len(drops),
    }


def l_loud(out, ref, gt, music_off, lag):
    # ponytail: integrated loudness approximated as mean-RMS ratio over the whole music region
    # (true ITU-R BS.1770 K-weighting is the upgrade path if |Δ| lands near the ±1 LU gate).
    e = len(ref)
    os_, oe_ = music_off + lag, min(music_off + e + lag, len(out))
    if oe_ <= os_:
        return {"loudness_shift_db": 0.0}
    o = np.sqrt(np.mean(out[os_:oe_] ** 2) + 1e-15)
    r = np.sqrt(np.mean(ref[:e] ** 2) + 1e-15)
    return {"loudness_shift_db": round(float(20 * np.log10(o / np.maximum(r, 1e-15))), 2)}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ref", required=True)
    ap.add_argument("--synth-in", required=True)
    ap.add_argument("--synth-out", required=True)
    ap.add_argument("--gt", required=True)
    ap.add_argument("--label", default="l")
    args = ap.parse_args()

    # Trust boundary: validate inputs once so failures are clear, not a stack trace.
    import os

    for p, nm in (
        (args.ref, "--ref"),
        (args.synth_in, "--synth-in"),
        (args.synth_out, "--synth-out"),
        (args.gt, "--gt"),
    ):
        if not os.path.isfile(p):
            ap.error(f"{nm} not found: {p}")

    ref, sr = mono(args.ref)
    inp, _ = mono(args.synth_in)
    out, _ = mono(args.synth_out)
    with open(args.gt) as f:
        gt = json.load(f)
    music_off = gt["music_offset_samples"]
    lag = align_lag(inp, out)

    score = {
        "label": args.label,
        "sample_rate": sr,
        "align_lag_samples": int(lag),
        "R_click": r_click(out, gt, music_off, lag),
        "O_sup": o_sup(out, ref, gt, music_off, lag),
        "M_noise": m_noise(out, ref, gt, music_off, lag),
        "A_pres": a_pres(out, inp, gt, music_off, lag),
        "B_tilt": b_tilt(out, ref, sr),
        "H_gate": h_gate(out, inp, gt, music_off, lag),
        "L_loud": l_loud(out, ref, gt, music_off, lag),
    }
    print(json.dumps(score, indent=2))
    outpath = args.label.replace("/", "_") + "_scorecard.json"
    with open(outpath, "w") as f:
        json.dump(score, f, indent=2)
    print(f"# wrote {outpath}")


if __name__ == "__main__":
    main()
