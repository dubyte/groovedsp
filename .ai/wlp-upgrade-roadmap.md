# WLP + Beyond — Upgrade Roadmap

From SOTA vinyl restoration deep-research (2026-06-28).
Target: ARM64 Cortex-A76, 29µs/frame, 48kHz/128-sample JACK buffer.

## Done

- [x] **1. TKEO → WLP** (PR #18)
  - p=8 LMS predictor + kurtosis gate (sample-level)
  - autocorrelation + Levinson-Durbin (block-level)
  - 4 regression tests added, 10/10 pass

## Next (one PR each, this order)

- [x] **2. Symmetry heuristic** (attack/decay symmetry check) ✅ PR #19
  - Mechanical clicks: symmetric rise/fall
  - Musical transients: fast attack, asymmetric exponential decay
  - Before interpolation, skip if asymmetric (musical), repair if symmetric (click)
  - Cost: ~6 multiplies per gap
  - 2 regression tests added, 12/12 pass

- [ ] **3. Cubic Hermite → Gap-wise Janssen interpolation**
  - Fit joint AR model to samples before AND after gap
  - Iteratively fill gap (3-5 iterations) for phase-coherent, spectrally correct fill
  - Cost: ~500 multiply-adds per gap (p=8, 3 iters, 15-sample gap)
  - Expected: audible improvement on pops >5 samples (not just dust ticks)

- [ ] **4. Stereo VAR interpolation**
  - Model left+right jointly: clean channel predicts damaged channel
  - Exploit groove damage asymmetry (dust on one wall, not both)
  - Cost: p² per sample instead of p (p=8 → 64 instead of 8 multiplies)
  - Expected: largest gain on real records where damage is single-channel

## Deferred

- [ ] **5. Hybrid PARCnet (AR + tiny NN for residual)**
  - AR predictor handles deterministic continuation
  - Pruned 1D-CNN or GRU (10-20 neurons) predicts non-linear residual
  - Only if 1-4 measured and still leave a gap
  - Risk: NN inference on real-time audio thread

## Tuning debt (post-merge validation)

- Kurtosis threshold (8.0) — real-vinyl A/B at 6.0/8.0/10.0
- LMS µ (0.001) — measure CII on clean music at 0.001/0.005/0.01
- CII dashboard scale (×500) — recalibrate for WLP's lower spike density
