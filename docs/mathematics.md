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
$$\hat{\xi}(k, l) = \alpha_{dd} \frac{|\hat{X}(k, l-1)|^2}{\lambda_d(k, l-1)} + (1 - \alpha_{dd}) \max(\gamma(k, l) - 1, 0)$$
where $\alpha_{dd} = 0.98$ is the recursive smoothing coefficient.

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

A rough signal presence indicator is derived from the ratio of instantaneous power to the local minimum:
$$p_{rough}(k, l) = 1 - \exp\left(-\frac{|Y(k, l)|^2}{P_{min}(k, l)}\right)$$
This rough SPP is then frequency-smoothed via a 3-bin moving average and recursively smoothed in time using a first-order filter to yield a refined continuous probability $p(k, l) \in [0, 1]$:
$$p_{refined}(k, l) = \frac{1}{3} \sum_{i=-1}^{1} p_{rough}(k+i, l)$$
$$p(k, l) = 0.9 \cdot p(k, l-1) + 0.1 \cdot p_{refined}(k, l)$$
This two-stage frequency-time smoothing of the SPP (not the power spectrum) matches the canonical IMCRA paper and ensures robust probability transitions without blurring the spectral estimate used for minimum tracking.

### Dynamic Tracker Freeze

The noise floor update rate is adaptively interpolated based on the continuous SPP indicator:
$$\alpha_d(k, l) = 0.996 \cdot p(k, l) + 0.85 \cdot (1 - p(k, l))$$

The noise power spectrum is updated recursively:
$$\lambda_d(k, l) = \alpha_d(k, l) \lambda_d(k, l-1) + (1 - \alpha_d(k, l)) |Y(k, l)|^2$$

*Key Advantage:* When music is active ($p \approx 1.0$), $\alpha_d$ approaches $1.0$, completely freezing the noise tracker. This prevents the algorithm from slowly swallowing sustained acoustic instruments or synthesizer notes.

---

## 4. Teager-Kaiser Energy & Gap-Spanning Cubic Repair

To target aggressive surface crackle and pops, the system runs a time-domain pre-processor using the Teager-Kaiser Energy Operator (TKEO).

### True Variance & TKEO Operation

The input signal is first High-Pass Filtered (HPF) to isolate high-frequency crackle transients. The non-linear energy operator $\Psi[\cdot]$ is computed:
$$\Psi[y(n)] = y^2(n-1) - y(n) y(n-2)$$

A dynamic threshold is calculated strictly from the true variance of the HPF block to ensure it scales precisely with the music's volume, preventing false triggers on loud high notes:
$$\sigma^2 = \frac{1}{R} \sum_{n=1}^{R} y^2(n)$$
$$\text{Trigger if: } |\Psi[y(n)]| > T_{click} \cdot \sigma^2$$

### Gap-Spanning Cubic Hermite Interpolation

When a crackle spike is detected, the region is dilated slightly to cover the transient shoulders. The entire corrupted gap is surgically removed and replaced using **Cubic Hermite Interpolation** anchored by the uncorrupted boundaries. This prevents the derivative discontinuities (clicks) caused by simple linear interpolation.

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

## 6. Continuous Frequency Shelf Integration

To safeguard low-end bass slam and high-end transient "shimmer", the MMSE suppression alpha is weighted by continuous, frequency-dependent crossfade curves:

$$\alpha(k) = S_{user} \cdot W_{band}(k) \cdot W_{gate}(k)$$

Instead of abrupt discrete bands, $W_{band}$ is constructed using bounded `smooth_step` interpolation:

- **Sub-Bass ($< 200\text{Hz}$):** Weight reduces to $0.2 \to 0.3$
- **Core Crackle ($2\text{kHz} - 8\text{kHz}$):** Weight boosted to $1.5 \to 2.5$ (dynamically scaled by CII)
- **Air Shimmer ($> 12\text{kHz}$):** Weight reduces to $0.15$

The continuous interpolation ensures mathematical continuity across the spectrum, preventing phase smearing and preserving the analog warmth of the original recording.

---

## 7. Data‑Driven Tuning (2026‑06‑26)

Real‑world vinyl captures across four records (clean, voice, damaged, near‑new) revealed that the V2.0 default parameters were overly aggressive. Three corrections were applied and verified:

### TKEO Threshold Curve

The click detection threshold was rescaled from a linear ramp to a half‑sensitivity curve:
$$\text{threshold}_{click} = 12.0 \cdot (1.0 - 0.5 \cdot s_{click}), \quad \text{min} = 0.5$$
$$\text{threshold}_{crackle} = 5.0 \cdot (1.0 - 0.5 \cdot s_{crackle}), \quad \text{min} = 0.2$$
This prevents the 100% setting from triggering on musical transients (threshold $6.0$ instead of $0.12$).

### Ephraim‑Malah Gain Floor

The minimum gain floor was lowered from $0.001$ to $0.00001$ to allow the adaptive noise floor (computed in `apply_settings.py` as $10^{-3.0 - 2.0 \cdot level}$) to take effect at higher restoration levels.

### Crest Factor Guard

If the TKEO repair reduces the crest factor of a high‑crest block ($>7.0$) by more than 30%, the repair is dampened by mixing 60% back toward the block mean. This preserves musical punch on damaged vinyl without affecting clean passages.
