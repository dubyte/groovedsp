#!/usr/bin/env python3
"""Ground-truth scorecard for the Groove DSP review loop (§8 metrics).

Given the clean reference, the corrupted synth_input, and the SVNR-reprocessed
synth_output, compute the §8 metrics from the exact same bytes. Sample alignment
(input→output DSP latency) is derived here by cross-correlating synth_output vs
synth_input.

Usage:
  python3 gt_score.py --ref clean.wav --synth-in synth_input.wav \
      --synth-out synth_l50.wav --gt ground_truth.json [--label l50]
"""

import argparse
import json
import os

import numpy as np

from analyze_captures import load_wav

SR = 48000
PAD_CLICK = 8  # ±samples padding around each injected click span
RING_CLICK = 512  # ±samples surrounding error-reference ring
C_CLICK_DB = 6.0  # residual if click-span error exceeds surrounding ring error by >6 dB
O_SUP_DB = 3.0  # music "eaten" if output suppressed this far below the reference
S_SILENT_DB = -54.0  # near-silent threshold (dBFS RMS) for M_noise frames
HOP = 512


def mono(path):
    data, sr = load_wav(path)
    return (data.mean(axis=1) if data.shape[1] >= 2 else data[:, 0]).astype(np.float32), sr


def match_ref_length(ref, target_len):
    if len(ref) < target_len:
        reps = -(-target_len // len(ref))
        ref = np.tile(ref, reps)
    return ref[:target_len].copy()


def db(x):
    return 20.0 * np.log10(np.maximum(np.abs(x), 1e-12))


def align_lag(ref_in, out):
    # lag d: out[n] ≈ ref_in[n - d].
    dmax = 3000
    best_d, best = 0, -np.inf
    ni, no = len(ref_in), len(out)
    for d in range(0, dmax):
        if d >= no or d >= ni:
            break
        length = min(no - d, ni)
        c = float(np.dot(out[d : d + length], ref_in[:length]))
        if abs(c) > best:
            best = abs(c)
            best_d = d
    return best_d


def _local_gain(sig_ring, ref_ring):
    denom = float(np.dot(ref_ring, ref_ring))
    if denom < 1e-8 * len(ref_ring):
        return 1.0
    g = float(np.dot(sig_ring, ref_ring)) / denom
    return float(np.clip(g, 0.5, 1.5))


def r_click(out, inp, ref, gt, music_off, lag):
    """Reference-error click evaluation (drift-compensated).

    Subtracts locally gain-matched clean reference so musical transients and slow
    ±1 dB drift do not trigger false residuals (0/60 on clean+hiss sanity check).
    """
    by_bucket = {b: [0, 0] for b in ("loud", "med", "quiet", "faint")}  # [residual, injected]
    attens_db = []
    residuals_dbfs = []
    atten_3db = 0

    dust = [d for d in gt["defects"] if d["type"] == "dust"]
    for d in dust:
        s, e = int(d["start"]), int(d["end"])
        rs, re = s - PAD_CLICK, e + PAD_CLICK
        rlo, rhi = rs - RING_CLICK, re + RING_CLICK
        if rlo < 0 or rhi > len(ref):
            continue
        ilo, ihi = music_off + rlo, music_off + rhi
        olo, ohi = ilo + lag, ihi + lag
        if ihi > len(inp) or ohi > len(out):
            continue

        span_len = re - rs
        ref_seg = ref[rlo:rhi]
        in_seg = inp[ilo:ihi]
        out_seg = out[olo:ohi]

        ref_ring = np.concatenate([ref_seg[:RING_CLICK], ref_seg[RING_CLICK + span_len :]])
        in_ring = np.concatenate([in_seg[:RING_CLICK], in_seg[RING_CLICK + span_len :]])
        out_ring = np.concatenate([out_seg[:RING_CLICK], out_seg[RING_CLICK + span_len :]])

        g_in = _local_gain(in_ring, ref_ring)
        g_out = _local_gain(out_ring, ref_ring)

        ref_span = ref_seg[RING_CLICK : RING_CLICK + span_len]
        err_in_span = in_seg[RING_CLICK : RING_CLICK + span_len] - g_in * ref_span
        err_in_ring = in_ring - g_in * ref_ring
        err_out_span = out_seg[RING_CLICK : RING_CLICK + span_len] - g_out * ref_span

        e_in = float(np.mean(err_in_span**2)) + 1e-15
        e_out = float(np.mean(err_out_span**2)) + 1e-15
        # Fixed physical reference floor (input groove hiss ring) so algorithms that also
        # clean surrounding hiss/music are not penalized by a shrinking denominator.
        e_ring = float(np.mean(err_in_ring**2)) + 1e-15

        prom_db = 10.0 * np.log10(e_out / e_ring)
        att_db = 10.0 * np.log10(e_in / e_out)
        is_residual = prom_db > C_CLICK_DB

        attens_db.append(att_db)
        if att_db >= 3.0:
            atten_3db += 1
        if is_residual:
            residuals_dbfs.append(float(db(err_out_span).max()))

        b = d.get("bucket", "")
        if b in by_bucket:
            by_bucket[b][1] += 1
            if is_residual:
                by_bucket[b][0] += 1

    total_inj = sum(v[1] for v in by_bucket.values())
    total_res = sum(v[0] for v in by_bucket.values())
    return {
        "residual_count": int(total_res),
        "injected_count": int(total_inj),
        "removal_pct": round(100.0 * (1.0 - total_res / max(total_inj, 1)), 1),
        "attenuated_3db_count": int(atten_3db),
        "median_atten_db": round(float(np.median(attens_db)) if attens_db else 0.0, 2),
        "min_atten_db": round(float(np.min(attens_db)) if attens_db else 0.0, 2),
        "mean_residual_dbfs": round(float(np.mean(residuals_dbfs)) if residuals_dbfs else -120.0, 2),
        "per_bucket": {b: {"removed": v[1] - v[0], "injected": v[1]} for b, v in by_bucket.items()},
    }


def o_sup(out, ref, gt, music_off, lag):
    fracs, dbdrops = [], []
    for s, e in gt["clean_regions"]:
        os_, oe_ = music_off + s + lag, music_off + e + lag
        rs, re = s, e
        if os_ < 0 or oe_ > len(out) or re > len(ref):
            continue
        o = np.abs(out[os_:oe_])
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
    nframes = len(ref) // HOP
    energies = []
    quiet_mask = []
    for f in range(nframes):
        rs = f * HOP
        rrms = db(np.sqrt(np.mean(ref[rs : rs + HOP] ** 2) + 1e-15))
        quiet_mask.append(rrms < S_SILENT_DB)
        os_ = music_off + rs + lag
        if os_ + HOP <= len(out):
            energies.append(float(np.mean(out[os_ : os_ + HOP] ** 2)))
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
            return None
        pre = float(np.mean(seg[:pk]))
        post = float(np.mean(seg[pk:]))
        if pre <= 0:
            return None
        return post / pre

    for k in gt["transient_onsets"]:
        io = music_off + k + lag
        ii = music_off + k
        sl_in = slope(inp, ii)
        sl_out = slope(out, io)
        if sl_in and sl_out:
            ratios.append(sl_out / sl_in)
    return {
        "mean_ratio": round(float(np.mean(ratios)) if ratios else 0.0, 3),
        "min_ratio": round(float(np.min(ratios)) if ratios else 0.0, 3),
        "n_onsets": len(ratios),
        "guard_ge_090_min": bool((np.min(ratios) >= 0.90) if ratios else False),
    }


def b_tilt(out, ref, sr, music_off=0, lag=0):
    # 1/3-octave long-term energy ratio out/ref over the aligned music region, slope dB/oct in 2-8kHz
    out_music = out[music_off + lag :]
    n = min(len(out_music), len(ref))
    of = np.abs(np.fft.rfft(out_music[:n])) / n
    rf = np.abs(np.fft.rfft(ref[:n])) / n
    freqs = np.fft.rfftfreq(n, 1 / sr)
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
        os_, oe_ = music_off + ps + lag, music_off + pe + lag
        is_, ie_ = music_off + ps, music_off + pe
        if oe_ >= n or ie_ >= len(inp):
            continue
        o_rms = np.sqrt(np.mean(out[os_:oe_] ** 2) + 1e-15)
        i_rms = np.sqrt(np.mean(inp[is_:ie_] ** 2) + 1e-15)
        drop = 20 * np.log10(np.maximum(i_rms, 1e-15) / np.maximum(o_rms, 1e-15))
        drops.append(float(drop))
        win = np.abs(out[os_ : os_ + int(SR * 0.5)])
        thr = np.maximum(o_rms, 1e-15) * 2
        idx = np.argmax(win < thr) if (win < thr).any() else len(win)
        attacks.append(float(idx / SR * 1000.0))
    return {
        "hiss_drop_db": round(float(np.mean(drops)) if drops else 0.0, 2),
        "gate_attack_ms": round(float(np.mean(attacks)) if attacks else 0.0, 1),
        "n_pauses": len(drops),
    }


def l_loud(out, ref, gt, music_off, lag):
    e = len(ref)
    os_, oe_ = music_off + lag, min(music_off + e + lag, len(out))
    if oe_ <= os_:
        return {"loudness_shift_db": 0.0}
    o = np.sqrt(np.mean(out[os_:oe_] ** 2) + 1e-15)
    r = np.sqrt(np.mean(ref[: oe_ - os_] ** 2) + 1e-15)
    return {"loudness_shift_db": round(float(20 * np.log10(o / np.maximum(r, 1e-15))), 2)}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ref", required=True)
    ap.add_argument("--synth-in", required=True)
    ap.add_argument("--synth-out", required=True)
    ap.add_argument("--gt", required=True)
    ap.add_argument("--label", default="l")
    args = ap.parse_args()

    for p, nm in (
        (args.ref, "--ref"),
        (args.synth_in, "--synth-in"),
        (args.synth_out, "--synth-out"),
        (args.gt, "--gt"),
    ):
        if not os.path.isfile(p):
            ap.error(f"{nm} not found: {p}")

    ref_raw, sr = mono(args.ref)
    inp, _ = mono(args.synth_in)
    out, _ = mono(args.synth_out)
    with open(args.gt) as f:
        gt = json.load(f)
    music_off = gt["music_offset_samples"]
    # Match synth_defects.py tiling so short reference WAVs work directly without manual pre-tiling.
    ref = match_ref_length(ref_raw, max(0, len(inp) - music_off))
    lag = align_lag(inp, out)

    score = {
        "label": args.label,
        "sample_rate": sr,
        "align_lag_samples": int(lag),
        "R_click": r_click(out, inp, ref, gt, music_off, lag),
        "O_sup": o_sup(out, ref, gt, music_off, lag),
        "M_noise": m_noise(out, ref, gt, music_off, lag),
        "A_pres": a_pres(out, inp, gt, music_off, lag),
        "B_tilt": b_tilt(out, ref, sr, music_off, lag),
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
