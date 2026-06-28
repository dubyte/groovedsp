# Expert Review Prompt — PR #19: Symmetry Heuristic

**PR:** <https://github.com/dubyte/groovedsp/pull/19>
**Model:** opencode-go/glm-5.2 (or any strong code-review model)
**Context:** Real-time vinyl restoration LADSPA plugin (Rust, ARM64 Cortex-A76, 48kHz/128-sample JACK buffer, ~29µs DSP budget per 512-sample frame)

---

## What changed

Added a symmetry heuristic between click detection and cubic Hermite interpolation. Before repairing a gap, the function checks whether the waveform slopes on both sides are symmetric (mechanical click) or asymmetric (musical transient with fast attack + slow decay).

### New function: `apply_symmetry_reject`

Located in `plugins/svnr/src/lib.rs`, called from `apply_wlp_repair` between Pass 1.5 (dilation) and Pass 2 (Hermite interpolation).

Algorithm:

1. Scan `repaired[]` for contiguous gaps
2. For each gap, compute `left_slope = |x[gap_start-1] - x[gap_start-5]|` (k=4 samples)
3. Compute `right_slope = |x[gap_end+5] - x[gap_end+1]|`
4. If `min(left, right) / max(left, right) < 0.4` → asymmetric → clear `repaired[i]` for gap

Boundary case: if `max_slope < 1e-10` (both zero, block edges), default to symmetric (don't reject).

### Files changed

| File | Change |
|------|--------|
| `plugins/svnr/src/lib.rs` | +42 line `apply_symmetry_reject()` function |
| `plugins/svnr/src/lib.rs` | 1-line call inserted in `apply_wlp_repair` |
| `plugins/svnr/src/lib.rs` | +2 tests |
| `README.md` | +"symmetry‑based transient rejection" in plugin description |
| `AGENTS.md` | +symmetry threshold in tuning constants |
| `docs/mathematics.md` §4 | New subsection |
| `.ai/wlp-upgrade-roadmap.md` | Item 2 marked done |

---

## What to review

### Correctness

1. **Slope ratio check**: is `min/max < 0.4` the right discriminator? A musical transient with fast attack (steep left slope) and slow decay (shallow right slope) gives e.g. `0.05/0.8 = 0.0625 < 0.4` → correctly rejected. A symmetric click on flat background gives e.g. `0.01/0.01 = 1.0 > 0.4` → correctly kept. But what about a click on a steep sine slope where `left ≈ right` still holds — does the ratio handle this?

2. **Boundary handling**: `gap_start > SYM_K` and `gap_end + 1 + SYM_K < HOP_SIZE`. If either is false, slope defaults to 0. Then `max_slope < 1e-10` → symmetric (keep). Is this correct for all edge cases? A click exactly at sample 0-4 of the block would have left_slope=0 even though there IS signal context before it (from the previous overlapping block).

3. **Interaction with dilation**: dilation widens gaps by ±3 samples. Does this affect the slope measurement points (gap_start-1, gap_end+1)? Those are adjacent to the dilated gap, which are the FIRST non-repaired samples — they should be clean signal. Verified?

4. **The `block` parameter is `&[f32]` (immutable)**: the function only reads, never writes to `block`. Correct.

### Performance

1. **Cost per gap**: 4 subtractions, 2 abs, 2 comparisons, 1 division per gap. Typical block has 0-3 gaps. Total: ~20 operations. Negligible.

2. **Loop structure**: two nested while loops scanning `repaired[]`. Worst case: every sample is a gap → ~250 iterations. Does this ever happen in practice? (Shouldn't — that would mean the entire block is corrupted.)

### Edge cases

1. **Overlapping gaps**: could two adjacent gaps merge after dilation, and the symmetry check operate on the merged gap correctly? Yes — dilation merges them, then symmetry checks the merged gap as one unit.

2. **Silence before attack**: a musical transient starting from silence has `left_slope ≈ 0`. The old logic (`min_s > 0.0`) defaulted to symmetric — fixed to `max_s < 1e-10` only. Verified in test.

3. **Tremolo/vibrato**: rapid amplitude modulation could make a click look asymmetric (left side on a peak, right side in a trough). Is the 4-sample window short enough that this is unlikely? At 5Hz tremolo, 4 samples = 0.08ms — negligible amplitude change within that window.

### Tuning constants

1. **`SYM_K = 4`**: 4 samples at 48kHz = 83µs. A dust click is 20-100µs. The slope window is comparable to the click width — is this intentional?

2. **Ratio `0.4`**: is there a theoretical basis for 0.4, or is it empirically chosen? The SugarCube uses envelope symmetry which is a similar concept but different implementation.

### Tests

1. **`test_symmetry_rejects_musical_transient`**: verifies fast attack + 50ms exp decay → rejected. Does 50ms decay produce enough asymmetry? At k=4, the decay slope is `exp(-0.08ms/50ms) ≈ 0.998` of the peak — almost flat. So left_slope is the rise (0→0.8 over one sample = 0.8), right_slope is near-zero → rejected. Correct.

2. **`test_symmetry_keeps_symmetric_click`**: impulse on flat DC background, 3 samples wide, symmetric. Ratios should be near 1.0 → kept. Correct.

3. **Missing test: click on steep sine slope**: a click on a sine wave where left and right slopes are equal (both following the sine). This should NOT be rejected — but is it tested? (Indirectly via `test_wlp_repair_click_on_signal` which passes, confirming the end-to-end pipeline works.)

---

## How to review

```bash
git clone https://github.com/dubyte/groovedsp.git
cd groovedsp
git checkout feature/symmetry-heuristic

# Read the new function
rg -A 50 "fn apply_symmetry_reject" plugins/svnr/src/lib.rs

# Read how it's called
rg -B2 -A2 "apply_symmetry_reject" plugins/svnr/src/lib.rs

# Run tests
cd plugins/svnr
cargo test -- --nocapture
cargo clippy --all-targets -- -D warnings

# Read docs
cat docs/mathematics.md | grep -A 15 "Symmetry-Based"
```

---

## Success criteria

- [ ] No correctness bugs in slope computation or ratio logic
- [ ] Boundary cases correctly handled (block edges, zero slopes)
- [ ] No regression on existing 10 tests
- [ ] 2 new tests exercise both reject and keep paths
- [ ] Docs accurately describe the algorithm
