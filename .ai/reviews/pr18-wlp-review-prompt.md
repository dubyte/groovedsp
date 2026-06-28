# Expert Review Prompt — PR #18: TKEO → WLP

**PR:** <https://github.com/dubyte/groovedsp/pull/18>
**Model:** opencode-go/glm-5.2 (or any strong code-review model)
**Context:** Real-time vinyl restoration LADSPA plugin (Rust, ARM64 Cortex-A76, 48kHz/128-sample JACK buffer, ~29µs DSP budget per 512-sample frame)

---

## What changed

Replaced the Teager-Kaiser Energy Operator (TKEO) click detector with a Warped Linear Prediction (WLP) detector at two levels:

### Level 1: Sample-by-sample detector (`WlpDetector` struct)

- **Old:** HPF → `x[n]² - x[n-1]·x[n+2]` → threshold at 15× running mean
- **New:** p=8 LMS-adapted linear predictor → prediction error → threshold at 10× mean_abs_error **AND** local kurtosis > 8.0

The kurtosis check is the key innovation: mechanical clicks produce isolated impulse errors (kurtosis ≫ 3, typically 16+). Musical transients produce structured, correlated errors (kurtosis ~ 3). This should reduce false positives on percussion/brass without the post-hoc crest guard.

### Level 2: Block-level repair (`apply_wlp_repair`)

- **Old:** HPF the block → TKEO energy → variance-normalized threshold → Hermite interpolate
- **New:** Autocorrelation + Levinson-Durbin LP fit (p=8) per block → prediction error RMS → same threshold logic → same Hermite interpolation

### Files changed

| File | Lines |
|------|-------|
| `plugins/svnr/src/lib.rs` | +171 / -131 |
| `plugins/svnr/Cargo.toml` | version bump 2.2.1 → 2.3.0 |

---

## What to review

### Correctness

1. **Levinson-Durbin recursion**: Is the implementation correct for p=8? Check the `lambda` accumulation loop (`lambda -= a[j] * r[k-j]`) and the reflection coefficient update (`a_new[j] = a[j] - lambda * a[k-j]`).

2. **Kurtosis computation**: Is `m4 / (m2 * m2)` correctly computing (non-excess) kurtosis? Is the `> 8.0` threshold reasonable for distinguishing single-impulse errors (kurtosis ~ 16) from Gaussian (kurtosis ~ 3)?

3. **LMS update direction**: `coeffs[i] += mu * err * history[j]` — is the sign correct? The prediction is `pred = Σ coeffs[i] * history[j]`, so `err = x - pred`. To reduce squared error, gradient descent is `coeffs += mu * err * history`. This looks right, but verify.

4. **History indexing**: The backward walk `j = (j + WLP_ORDER - 1) % WLP_ORDER` — does this correctly access history from most-recent to oldest?

### Performance (29µs budget)

1. **f64 kurtosis on NEON**: ARM NEON only vectorizes f32. The kurtosis loop casts to f64 for precision. 16 values × 512 samples/frame × 2 channels = ~16k scalar f64 ops/frame. At 2.4 GHz that's ~240 f64 ops in 29µs. Is this acceptable, or should it be f32 with Kahan summation?

2. **Autocorrelation per block**: 8 lags × 512 f64 multiply-adds = ~4096 ops. Plus Levinson-Durbin (~64 ops) and prediction error (~4032 ops). Total block-level: ~8k ops. Reasonable?

### Edge cases

1. **Startup**: On the first ~500 samples, LMS coeffs are zero, prediction is zero, error = signal. Does `mean_abs_error` tracking handle this window without false positives? (It starts at 0.0001 and adapts with α=0.999.)

2. **Silence after loud passage**: When music stops abruptly, the predictor is adapted to the previous signal. Prediction error spikes temporarily. Does this trigger false click detection?

3. **DC offset**: Old code had an explicit HPF. WLP has no explicit DC removal. Will LMS adapt to DC offset fast enough, or do the first few blocks risk false positives?

4. **Detection starts at sample 8** (LP_ORDER): Old code detected from sample 1. With 50% overlap-add, clicks at block boundaries are covered. Is there any edge case where a click at samples 0-7 is permanently missed?

### Tuning constants

1. **Kurtosis threshold 8.0**: Too aggressive? A click on a sustained chord may only push kurtosis to 5-6 because the chord's own prediction errors dilute the impulse.

2. **LMS µ = 0.001**: Too slow? Convergence time is ~1000 samples (20ms). During that window, the sample-by-sample detector is essentially blind.

3. **Error threshold 10.0 × mean_abs_error**: Old TKEO used 15.0 × mean_tkeo. WLP's prediction error has different statistics (lower baseline, higher peaks on clicks). Is 10.0 the right multiplier?

### Test coverage

1. The only test (`test_wlp_detection`) verifies silence doesn't trigger, and a single 1.0 impulse does trigger. What's missing:
    - Musical transient (e.g., 500Hz sine burst with exponential decay) should NOT trigger
    - Click on top of loud signal should trigger
    - CII should stay low on clean music

---

## How to review

```bash
# Clone and checkout the PR branch
git clone https://github.com/dubyte/groovedsp.git
cd groovedsp
git checkout feature/wlp-detection

# Read the full diff
git diff main..feature/wlp-detection

# Build and test
cd plugins/svnr
cargo test --verbose
cargo clippy --all-targets -- -D warnings

# Read the key sections
# - WlpDetector: search for "struct WlpDetector"
# - apply_wlp_repair: search for "fn apply_wlp_repair"
# - Levinson-Durbin: search for "Levinson-Durbin"
```

---

## Success criteria for this PR

- [ ] No correctness bugs in Levinson-Durbin or LMS update
- [ ] Performance fits in 29µs budget
- [ ] No regression on existing test suite
- [ ] Identified tuning constants that need real-vinyl validation
- [ ] Kurtosis guard is theoretically sound for click vs. transient discrimination
