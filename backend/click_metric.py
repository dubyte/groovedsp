#!/usr/bin/env python3
"""Multi-WAV CLI wrapper around gt_score.r_click for rapid A/B comparison.

Usage:
  PYTHONPATH=backend python3 backend/click_metric.py ref.wav synth_in.wav gt.json out1.wav [...]
"""

import json
import sys

import numpy as np

from gt_score import align_lag, match_ref_length, mono, r_click


def main():
    ref_raw, _ = mono(sys.argv[1])
    inp, _ = mono(sys.argv[2])
    with open(sys.argv[3]) as f:
        gt = json.load(f)
    off = gt["music_offset_samples"]
    ref = match_ref_length(ref_raw, max(0, len(inp) - off))

    rng = np.random.default_rng(0)
    sanity = np.zeros_like(inp)
    sanity[off : off + len(ref)] = ref + rng.standard_normal(len(ref)).astype(np.float32) * (10.0 ** (-48.0 / 20.0))
    s_res = r_click(sanity, inp, ref, gt, off, 0)
    i_res = r_click(inp, inp, ref, gt, off, 0)
    print(
        f"sanity(clean+white) residual {s_res['residual_count']}/{s_res['injected_count']}   "
        f"synth_in residual {i_res['residual_count']}/{i_res['injected_count']}"
    )
    for p in sys.argv[4:]:
        out, _ = mono(p)
        lag = align_lag(inp, out)
        rc = r_click(out, inp, ref, gt, off, lag)
        print(
            f"{p:28s} lag={lag:5d} res={rc['residual_count']:2d}/{rc['injected_count']} "
            f"rem={rc['removal_pct']:5.1f}%  >=3dB={rc['attenuated_3db_count']:2d}/{rc['injected_count']}  "
            f"med={rc['median_atten_db']:5.1f}dB min={rc['min_atten_db']:5.1f}dB"
        )


if __name__ == "__main__":
    main()
