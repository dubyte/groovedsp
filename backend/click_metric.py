#!/usr/bin/env python3
"""Reference-error click metric (companion to gt_score.R_click).

gt_score.R_click compares raw output peak to median power, which flags 59/60
sites even on an uncorrupted music reference (music crest > 6 dB).

Here we measure waveform error e = aligned_signal - ref inside each injected
dust-click span (+-PAD):
  1. Direct click attenuation: 10*log10(E_in_span / E_out_span) in dB
     (immune to collateral error outside the click span).
  2. Local residual prominence: 10*log10(E_out_span / E_out_ring) > C_DB.

Usage:
  PYTHONPATH=backend python3 backend/click_metric.py ref.wav synth_in.wav gt.json out1.wav [...]
"""

import json
import sys

import numpy as np

from gt_score import align_lag, mono

PAD = 8
RING = 512
C_DB = 6.0


def score(err, gt, off):
    res = 0
    span_err = []
    spans = [(d["start"], d["end"]) for d in gt["defects"] if d["type"] == "dust"]
    for s, e in spans:
        lo, hi = off + s - PAD, off + e + PAD
        if lo - RING < 0 or hi + RING >= len(err):
            continue
        span = err[lo:hi]
        ring = np.concatenate([err[lo - RING : lo], err[hi : hi + RING]])
        r = 10.0 * np.log10((float(np.mean(span**2)) + 1e-15) / (float(np.mean(ring**2)) + 1e-15))
        if r > C_DB:
            res += 1
        span_err.append(float(np.mean(span**2)) + 1e-15)
    return res, len(spans), np.array(span_err)


def main():
    ref, _ = mono(sys.argv[1])
    inp, _ = mono(sys.argv[2])
    with open(sys.argv[3]) as f:
        gt = json.load(f)
    off = gt["music_offset_samples"]
    n = len(ref)

    def err_of(sig, lag):
        e = np.zeros(off + n + lag + 1, dtype=np.float32)
        seg = sig[off + lag : off + lag + n]
        m = len(seg)
        e[off : off + m] = seg - ref[:m]
        return e

    rng = np.random.default_rng(0)
    sanity = np.zeros_like(inp)
    sanity[off : off + n] = ref + rng.standard_normal(n).astype(np.float32) * (10.0 ** (-42.0 / 20.0))
    r0, tot, _ = score(err_of(sanity, 0), gt, off)
    ri, _, ei = score(err_of(inp, 0), gt, off)
    print(f"sanity(clean+white) residual {r0}/{tot}   synth_in residual {ri}/{tot}")
    for p in sys.argv[4:]:
        out, _ = mono(p)
        lag = align_lag(inp, out)
        ro, _, eo = score(err_of(out, lag), gt, off)
        att = 10.0 * np.log10(ei / eo)
        att_3db = int(np.sum(att >= 3.0))
        print(
            f"{p:28s} lag={lag:5d} prom_res={ro:2d}/{tot}  >=3dB_fixed={att_3db:2d}/{tot}  "
            f"atten_med={float(np.median(att)):5.1f}dB min={float(att.min()):5.1f}dB"
        )


if __name__ == "__main__":
    main()
