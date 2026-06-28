# Groove DSP Mathematical Documentation

Groove DSP employs a multi-stage real-time audio restoration pipeline designed specifically for vinyl playback. The core surface noise reduction is performed in the frequency domain by the custom Rust LADSPA plugin (`svnr`). This document details the mathematical framework and algorithms behind the V2 Architecture restoration process.

---

## 1. Short-Time Fourier Transform (STFT) Analysis & Synthesis

The continuous audio stream is segmented into overlapping frames, windowed, and transformed into the frequency domain.

### Analysis

- **Frame Size ($N$):** $1024$ samples
- **Hop Size ($R$):** $512$ samples (50% overlap)
- **Window Function ($w(n)$):** Periodic sqrt-Hann window to perfectly satisfy the Constant Overlap-Add (COLA) constraint:
  $$w(n) = \sqrt{0.5 \left( 1 - \cos\left( \frac{2\pi n}{N} \right) \right)}, \quad 0 \le n < N$$
  *(Note: The denominator is exactly $N$ to preserve periodicity and symmetry across overlaps).*
- **FFT:** Transforms a real signal block of size $N$ into $M = N/2 + 1 = 513$ complex bins:
  $$Y(k, l) = \sum_{n=0}^{N-1} x(l \cdot R + n) w(n) e^{-j \frac{2\pi}{N} k n}$$

### Synthesis (IFFT & Overlap-Add)

- Reconstructed spectral bins are transformed back into time-domain grains via the Inverse DFT (IFFT).
- A synthesis window and scaling factor are applied to reconstruct the output stream:
  $$x_{out}(n) = \sum_{l} x_{grain}(n - l \cdot R) \cdot w(n - l \cdot R) \cdot \frac{1}{N}$$
  where the factor $\frac{1}{N}$ compensates for the unnormalized IFFT. The sqrt-Hann analysis and synthesis windows combine to a standard Hann window whose COLA sum is exactly $1.0$ at 50% overlap, requiring no further division.

---

## 2. Ephraim-Malah MMSE-STSA Gain Estimation

The core noise reduction uses the Ephraim-Malah Minimum Mean-Square Error Short-Time Spectral Amplitude (MMSE-STSA) estimator. This algorithm computes a gain factor $G(k, l) \in [0, 1]$ applied to each complex bin $Y(k, l)$ to estimate the clean signal spectral magnitude $\hat{X}(k, l) = G(k, l) Y(k, l)$.

### Signal & Noise Models

The complex clean spectral components $X(k, l)$ and noise components $D(k, l)$ are modeled as zero-mean, independent Gaussian random variables. The noise variance (power spectral density) for bin $k$ is defined as:
$$\lambda_d(k, l) = E\left[ |D(k, l)|^2 \right]$$

### SNR Parameters

The gain estimator is driven by two signal-to-noise ratios (SNRs):

1. **A Posteriori SNR ($\gamma(k, l)$):** The instantaneous ratio of noisy signal power to noise floor power:
   $$\gamma(k, l) = \frac{|Y(k, l)|^2}{\lambda_d(k, l)}$$
2. **A Priori SNR ($\xi(k, l)$):** The ratio of clean signal power to noise floor power.

### Decision-Directed Estimation of $\xi(k, l)$

To prevent rapid spectral amplitude fluctuations that cause "musical noise" (watery artifacts), the a priori SNR is updated using Decision-Directed (DD) smoothing:
$$\hat{\xi}(k, l) = \alpha_{dd} \frac{|\hat{X}(k, l-1)|^2}{\lambda_d(k, l)} + (1 - \alpha_{dd}) \max(\gamma(k, l) - 1, 0)$$
where $\alpha_{dd} = 0.92$ is the recursive smoothing coefficient.

*Implementation note:* the denominator uses the **current** noise estimate $\lambda_d(k, l)$ rather than the previous frame's $\lambda_d(k, l-1)$. Since MCRA updates slowly ($\alpha_d \in [0.85, 1.0]$), the frame‑to‑frame change is negligible (<0.1 dB impact on gain). This matches the actual code path.

### MMSE-STSA Gain Formula

The optimal gain function under the MMSE-STSA criterion is:
$$G(k, l) = \frac{\sqrt{\pi}}{2} \frac{\sqrt{v(k, l)}}{\gamma(k, l)} \exp\left( -\frac{v(k, l)}{2} \right) \left[ (1 + v(k, l)) I_0\left( \frac{v(k, l)}{2} \right) + v(k, l) I_1\left( \frac{v(k, l)}{2} \right) \right]$$
where $v(k, l) = \frac{\xi(k, l)}{1 + \xi(k, l)} \gamma(k, l)$. The confluent hypergeometric factor is precalculated and loaded into a Look-Up Table (LUT) for real-time performance.

---

## 3. Improved Minima Controlled Recursive Averaging (IMCRA)

To track the noise floor power spectrum $\lambda_d(k, l)$ dynamically, Groove DSP implements Improved MCRA (IMCRA), which uses continuous Signal Presence Probability (SPP) instead of binary decisions.

### Power Spectrum Smoothing

The noisy power spectrum is smoothed temporally to reduce variance. No frequency-domain smoothing is applied to the power — that is reserved for the SPP refinement stage:
$$P_{smooth}(k, l) = \alpha_s P_{smooth}(k, l-1) + (1 - \alpha_s) |Y(k, l)|^2$$

### Minimum Tracking

A sliding minimum of the temporally-smoothed power spectrum is tracked over two overlapping observation windows of size $D$ (representing $\approx 0.5$ seconds):
$$P_{min}(k, l) = \min_{l' \in [l-D, l]} P_{smooth}(k, l')$$

### Continuous Signal Presence Probability (SPP)

A rough signal presence indicator uses a decision-directed a priori SNR estimate (rather than the simpler power‑ratio exponential in canonical IMCRA) for more conservative noise tracking — vinyl restoration must not absorb sustained tones:
$$\xi_{rough}(k, l) = 0.92 \cdot \xi_{rough}(k, l-1) + 0.08 \cdot \max(\gamma_{rough}(k, l) - 1, 0)$$
$$v_{rough}(k, l) = \frac{\xi_{rough}(k, l)}{1 + \xi_{rough}(k, l)} \cdot \gamma_{rough}(k, l)$$
$$p_{rough}(k, l) = 1 - \frac{1}{1 + \xi_{rough}(k, l)} \cdot \exp(-v_{rough}(k, l))$$
This rough SPP is then frequency-smoothed via a 3-bin moving average and recursively smoothed in time using a first-order filter to yield a refined continuous probability $p(k, l) \in [0, 1]$:
$$p_{refined}(k, l) = \frac{1}{3} \sum_{i=-1}^{1} p_{rough}(k+i, l)$$
$$p(k, l) = 0.9 \cdot p(k, l-1) + 0.1 \cdot p_{refined}(k, l)$$
This two-stage frequency-time smoothing of the SPP (not the power spectrum) matches the canonical IMCRA paper and ensures robust probability transitions without blurring the spectral estimate used for minimum tracking.

### Dynamic Tracker Freeze

The noise floor update rate is adaptively interpolated based on the continuous SPP indicator:
$$\alpha_d(k, l) = 1.0 \cdot p(k, l) + 0.85 \cdot (1 - p(k, l))$$

*Key Advantage:* When music is active ($p \approx 1.0$), $\alpha_d = 1.0$, **completely freezing** the noise tracker. This prevents the algorithm from slowly absorbing sustained acoustic instruments. The old value $0.996$ allowed ~0.4% leakage per frame; $1.0$ is a true hard freeze (verified H5, 2026‑06‑27).

The noise power spectrum is updated recursively:
$$\lambda_d(k, l) = \alpha_d(k, l) \lambda_d(k, l-1) + (1 - \alpha_d(k, l)) |Y(k, l)|^2$$

*Key Advantage:* When music is active ($p \approx 1.0$), $\alpha_d$ approaches $1.0$, completely freezing the noise tracker. This prevents the algorithm from slowly swallowing sustained acoustic instruments or synthesizer notes.

---

## 4. Warped Linear Prediction & Gap-Spanning Cubic Repair

To target aggressive surface crackle and pops, the system runs a time-domain pre-processor using Warped Linear Prediction (WLP) with kurtosis‑gated detection.

### Two‑Level Architecture

**Sample‑level (WlpDetector):** an order‑8 LMS‑adapted linear predictor tracks the signal covariance online. Prediction error $e[n] = x[n] - \hat{x}[n]$ is tested for two conditions simultaneously:

1. **Magnitude:** $|e[n]| > 10 \cdot \overline{|e|}$ (adaptive threshold)
2. **Non‑Gaussianity:** local kurtosis $\kappa = m_4 / m_2^2 > 8.0$ over the last 16 error samples

Mechanical clicks produce isolated impulse errors ($\kappa \gg 3$, typically 16+). Musical transients produce structured, correlated errors ($\kappa \sim 3$). This gate distinguishes clicks from percussive attacks that a simple energy operator (TKEO) would falsely trigger on.

**Block‑level (`apply_wlp_repair`):** each 512‑sample block is fitted with an order‑8 linear predictor via autocorrelation + Levinson‑Durbin recursion. The prediction error RMS replaces HPF variance as the normalizing baseline:
$$\sigma_e^2 = \frac{1}{N-p} \sum_{n=p}^{N-1} (x[n] - \sum_{i=1}^{p} a_i x[n-i])^2$$
$$\text{Trigger if: } |e[n]| > T_{click} \cdot \sigma_e$$

Levinson‑Durbin solves the normal equations $R\alpha = r$ in $O(p^2)$ per block — negligible in the 29µs budget.

### Symmetry-Based Musical Transient Rejection

After detection but before interpolation, each gap is checked for attack/decay symmetry. Mechanical clicks are Dirac‑like symmetric impulses (attack $\approx$ decay). Musical transients have a fast attack but slow, exponential, asymmetric decay from instrument resonance.

The check computes the absolute slope over $k=4$ samples on each side of the gap:
$$s_L = |x[g_{start}-1] - x[g_{start}-1-k]|, \quad s_R = |x[g_{end}+1+k] - x[g_{end}+1]|$$
If $\min(s_L, s_R) / \max(s_L, s_R) < 0.4$, the gap is asymmetric — a musical transient — and the repair is cancelled. Mechanical clicks are symmetric Dirac-like impulses; musical transients have fast attack + slow exponential decay from instrument resonance. At block boundaries where one side is unmeasurable, the repair is kept (can't judge).

**Cost:** ~4 subtractions + 1 division per gap. **Expected:** eliminates false positives on percussion/brass that survive the kurtosis gate.

### Gap-wise Janssen Interpolation

When a crackle spike is detected, the region is dilated slightly to cover the transient shoulders. The corrupted gap is replaced using **Janssen interpolation**: an order‑$p=8$ AR model is fitted jointly to the known samples on both sides of each gap (via autocorrelation + Levinson‑Durbin), then the missing samples are filled iteratively — 3 forward/backward passes — until the fill is phase‑coherent and spectrally consistent with the surrounding signal. The model assumes spectral stationarity across the gap.

Forward pass (left→right): $\hat{x}[n] = \sum_{k=1}^{p} a_k \, x[n-k]$  
Backward pass (right→left): $\hat{x}[n] = \sum_{k=1}^{p} a_k \, x[n+k]$

This replaces the previous Cubic Hermite interpolation, which produced a smooth but spectrally generic bridge. Janssen fills gap samples with the same spectral envelope as the local signal, eliminating the subtle spectral hole that Hermite left on pops larger than ~5 samples.

**Cost:** ~10³ multiply‑adds per gap ($p=8$, 3 iterations, typical 15‑sample gap) — well within budget. Gaps ≤ 3 samples or with fewer than $p$ known samples on either side fall back to linear interpolation.

The density of repaired samples is tracked as the **Crackle Intensity Index (CII)**, which dynamically scales up the high-frequency MMSE suppression strength during severe vinyl wear.

---

## 5. Dynamic Silence Gating & Envelope Tracking

To aggressively eliminate groove hiss between tracks, a fast-attack, slow-release RMS envelope dynamically modulates the restoration strength.

### `env_rms` Envelope Tracker

The incoming block RMS is tracked with an asymmetric attack/release filter:

- **Attack:** Instantaneous (captures transients to prevent gate clipping)
- **Release:** Exponential decay ($\approx 100\text{ms}$)
This prevents the gate from violently tracking zero-crossings (amplitude modulation) during low-frequency waveforms.

### Downward Expansion Gate

If `env_rms` falls below a dynamically tracked minimum noise floor threshold, a `gate_factor` smoothly interpolates from $0.0 \to 1.0$. This factor drives the baseline frequency suppression weights to maximum, silencing inter-track hiss.

---

## 6. Frequency Shelf Weighting

The MMSE suppression alpha is weighted by frequency-dependent shelving filters to protect bass warmth and treble air:

$$\alpha(k) = S_{user} \cdot W_{band}(k) \cdot W_{freq}(k)$$

### Band Weight ($W_{band}$)

Discrete three‑band split scaled by CII:

| Band | Range | Weight |
|---|---|---|
| Sub‑bass | < 500 Hz | $0.2$ |
| Midrange | 500 Hz – 4 kHz | $0.7$ |
| High‑frequency | > 4 kHz | $1.5 + 0.2 \cdot \text{CII}$ (on transient blocks) or $1.5 + 1.0 \cdot \text{CII}$ (steady‑state) |

*H4 (2026‑06‑27):* on musical‑transient blocks (detected by spectral flux), only 20% of the rolling CII feeds the high‑freq boost — preventing treble dulling from TKEO firing on hi‑hats/picks.

### Frequency Weight ($W_{freq}$)

Continuous with silence‑gate interpolation:

| Band | Range | Weight |
|---|---|---|
| Bass | < 200 Hz | $0.3$ |
| Midrange | 200 Hz – 2 kHz | $1.0$ |
| Crackle (primary) | 2 kHz – 8 kHz | $1.5$ |
| Upper treble | 8 kHz – 12 kHz | $0.6$ |
| Air shimmer | > 12 kHz | $0.15$ |

When the silence gate is active ($\text{gate} \to 1.0$), all weights interpolate toward $1.0$ to fully mute residual hiss:
$$W_{freq}(k) = W_{base}(k) \cdot (1 - g) + 1.0 \cdot g$$

### Transient Protection (H13, 2026‑06‑28)

When spectral flux detects a musical transient, MMSE suppression strength is multiply by $0.0$ (complete bypass) on the transient frame and the following 2 blocks (~5.3 ms). This prevents transient‑onset smearing (A_pres min improved from 0.777 to 0.838). Residual smear (~16%) is from OLA windowing — a hard ceiling for $N=1024$ block‑based FFT.

*Implementation note:* the code uses discrete `if/else` bands rather than continuous `smooth_step` interpolation. The discrete bands are simpler and produce no measurable phase artifacts at 50% overlap.

---

## 7. Data‑Driven Tuning (2026‑06‑26 to 2026‑06‑28)

Real‑world vinyl captures across four records (clean, voice, damaged, near‑new) plus a synthetic harness revealed that the V2.0 default parameters were overly aggressive. Six corrections were applied and verified:

### H2 — WLP Half‑Sensitivity Curve (L001)

The click detection threshold was rescaled from a linear ramp to a half‑sensitivity curve.
In v2.3.0 the feature under test changed from TKEO energy to LP prediction error, but the
threshold formula is unchanged:
$$\text{threshold}_{click} = 12.0 \cdot (1.0 - 0.5 \cdot s_{click}), \quad \text{min} = 0.5$$
$$\text{threshold}_{crackle} = 5.0 \cdot (1.0 - 0.5 \cdot s_{crackle}), \quad \text{min} = 0.2$$
This prevents the 100% setting from triggering on musical transients (threshold $6.0$ instead of $0.12$).
**Synthetic A/B:** B_tilt −1.928→−1.483 (guard FAIL→PASS).

### H3 — Crest Factor Guard (L003)

If the WLP repair reduces the crest factor of a high‑crest block ($>7.0$) by more than 30%, the repair is dampened by blending 40% toward the block mean ($0.4 \cdot \text{mean} + 0.6 \cdot \text{sample}$). This preserves musical punch on damaged vinyl.
In v2.3.0 the kurtosis gate reduces false positives, making this guard a safety net rather than the primary defense.
**Synthetic A/B:** A_pres min 0.453→0.488.

### H4 — CII Dampening on Transients

On musical‑transient blocks (spectral flux $>2\times$ mean), only 20% of the rolling Crackle Intensity Index feeds the high‑freq MMSE boost. With the kurtosis gate in v2.3.0, CII on musical passages is naturally lower (non‑impulsive errors are suppressed), so this dampening is now a safety net.
**Synthetic A/B:** B_tilt −1.483→−1.233.

### H5 — MCRA Noise Tracker Hard Freeze

Changed $\alpha_{d,\text{slow}}$ from $0.996$ to $1.0$, completely freezing the noise estimate when music is present. Prevents long sustained notes from being slowly absorbed into the noise floor.
**Synthetic A/B:** all metrics flat (latent improvement; matters on real vinyl with long inter‑track silence).

### H12 — Faster DD Transient Tracking

Lowered $\alpha_{dd}$ from $0.98$ to $0.92$, reducing the DD tracker rise time from ~133 ms to ~32 ms (4× faster). Transients are no longer smeared by slow‑decay suppression.
**Synthetic A/B:** B_tilt −1.557→−1.111 (PASS), O_sup 14.8%→13.8%.

### H13 — Kill MMSE on Transient Frames

When spectral flux detects a musical onset, MMSE suppression strength is multiplied by $0.0$ (complete bypass) for the transient frame plus 2 hold blocks. This prevents transient‑onset smearing.
**Synthetic A/B:** A_pres min 0.777→0.838 (+0.061), B_tilt −1.111→−0.845.

### Ephraim‑Malah Gain Floor (L002 — Falsified)

The minimum gain floor was lowered from $0.001$ to $0.00001$ in `apply_settings.py`, but H1 synthetic ablation proved it **has zero effect** at any restoration level. The effective floor = `noise_val * floor_val` only bites in digital silence; on music + clicks, the MMSE gain + alpha dominate. The clamp is inert — left as a latent consistency fix.

### Killed Hypotheses

- **H1**: floor clamp removal — inert (reverted).
- **H6**: dilation wider — regresses musicality.
- **H7**: click‑frame MMSE attenuation — catches clicks but eats 30% music.
- **H8/H9/H10**: per‑bin click suppression — O_sup regresses, R_click flat.
- **H11**: lower WLP thresholds — B_tilt regresses, R_click flat.
- **H14**: WLP onset gate — redundant with H13.
