# Groove DSP Mathematical Documentation

Groove DSP employs a multi-stage real-time audio restoration pipeline designed specifically for vinyl playback. The core surface noise reduction is performed in the frequency domain by the custom Rust LADSPA plugin (`svnr`). This document details the mathematical framework and algorithms behind the restoration process.

---

## 1. Short-Time Fourier Transform (STFT) Analysis & Synthesis

The continuous audio stream is segmented into overlapping frames, windowed, and transformed into the frequency domain. 

### Analysis
- **Frame Size ($N$):** $1024$ samples
- **Hop Size ($R$):** $512$ samples (50% overlap)
- **Window Function ($w(n)$):** Periodic Hanning window to satisfy the Constant Overlap-Add (COLA) constraint:
  $$w(n) = 0.5 \left( 1 - \cos\left( \frac{2\pi n}{N - 1} \right) \right), \quad 0 \le n < N$$
- **FFT:** Transforms a real signal block of size $N$ into $M = N/2 + 1 = 513$ complex bins:
  $$Y(k, l) = \sum_{n=0}^{N-1} x(l \cdot R + n) w(n) e^{-j \frac{2\pi}{N} k n}$$
  where $k$ represents the frequency bin index and $l$ represents the frame index.

### Synthesis (IFFT & Overlap-Add)
- Reconstructed spectral bins are transformed back into time-domain grains via the Inverse DFT (IFFT).
- A synthesis window and scaling factor are applied to reconstruct the output stream:
  $$x_{out}(n) = \sum_{l} x_{grain}(n - l \cdot R) \cdot w(n - l \cdot R) \cdot \frac{1}{N}$$
  where the factor $\frac{1}{N}$ compensates for the unnormalized IFFT. The sqrt-Hann analysis and synthesis windows combine to a Hann window whose COLA sum is 1.0 at 50% overlap, so no additional window normalization is required.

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
2. **A Priori SNR ($\xi(k, l)$):** The ratio of clean signal power to noise floor power:
   $$\xi(k, l) = \frac{E\left[ |X(k, l)|^2 \right]}{\lambda_d(k, l)}$$

### Decision-Directed Estimation of $\xi(k, l)$
To prevent the rapid spectral amplitude fluctuations that cause "musical noise" (watery artifacts), the a priori SNR is updated using the Decision-Directed (DD) method smoothing:
$$\hat{\xi}(k, l) = \alpha_{dd} \frac{|\hat{X}(k, l-1)|^2}{\lambda_d(k, l-1)} + (1 - \alpha_{dd}) \max(\gamma(k, l) - 1, 0)$$
where $\alpha_{dd} = 0.98$ is the recursive smoothing coefficient.

### MMSE-STSA Gain Formula
The optimal gain function under the MMSE-STSA criterion is:
$$G(k, l) = \frac{\sqrt{\pi}}{2} \frac{\sqrt{v(k, l)}}{\gamma(k, l)} \exp\left( -\frac{v(k, l)}{2} \right) \left[ (1 + v(k, l)) I_0\left( \frac{v(k, l)}{2} \right) + v(k, l) I_1\left( \frac{v(k, l)}{2} \right) \right]$$
where:
- $v(k, l) = \frac{\xi(k, l)}{1 + \xi(k, l)} \gamma(k, l)$
- $I_0$ and $I_1$ are the modified Bessel functions of the first kind of zeroth and first order, respectively.

*Optimization Note:* To maintain low latency, the confluent hypergeometric factor $M(v) = \exp(-v/2) [ (1+v)I_0(v/2) + vI_1(v/2) ]$ is precalculated and loaded into a Look-Up Table (LUT) in `lib.rs`, with linear interpolation used at runtime.

---

## 3. Minima Controlled Recursive Averaging (MCRA)

To track the noise floor power spectrum $\lambda_d(k, l)$ dynamically, Groove DSP implements Minima Controlled Recursive Averaging (MCRA). This algorithm differentiates between signal presence and background noise by monitoring local minima.

### Power Smoothing
The noisy power spectrum is smoothed temporally:
$$P_{smooth}(k, l) = \alpha_s P_{smooth}(k, l-1) + (1 - \alpha_s) |Y(k, l)|^2$$
where $\alpha_s = 0.92$.

### Minimum Tracking
A sliding minimum of the smoothed power spectrum is tracked over two overlapping observation windows of size $D = 2 \cdot M_{half}$ (where $M_{half} = 47$ frames, representing $\approx 0.5$ seconds):
$$P_{min}(k, l) = \min_{l' \in [l-D, l]} P_{smooth}(k, l')$$

### Signal Presence Decision
The ratio of smoothed power to the local minimum determines signal presence:
$$S_r(k, l) = \frac{P_{smooth}(k, l)}{P_{min}(k, l)}$$
$$I(k, l) = \begin{cases} 1 & \text{if } S_r(k, l) > \delta_{mcra} \\ 0 & \text{otherwise} \end{cases}$$
where $\delta_{mcra} = 2.5$ is the decision threshold.

### Dynamic Tracker Freeze
The noise floor update rate is adaptively altered based on the presence decision indicator:
$$\alpha_d(k, l) = \alpha_{slow} \cdot I(k, l) + \alpha_{fast} \cdot (1 - I(k, l))$$
where:
- $\alpha_{slow} = 1.0$ (Dynamic freeze)
- $\alpha_{fast} = 0.85$ (Averages quiet passages)

The noise power spectrum is updated recursively:
$$\lambda_d(k, l) = \alpha_d(k, l) \lambda_d(k, l-1) + (1 - \alpha_d(k, l)) |Y(k, l)|^2$$

*Key Advantage:* Because $\alpha_{slow} = 1.0$, when music is active ($I(k,l) = 1$), the noise update freezes completely. This prevents the tracker from slowly swallowing sustained acoustic instruments or synthesizer notes.

---

## 4. Teager-Kaiser Energy & Crackle Intensity Index (CII)

To target continuous surface crackle and pops without dampening overall brightness, the system dynamically calculates a Crackle Intensity Index (CII) in the time domain using the Teager-Kaiser Energy Operator (TKEO).

### Pre-Filtering
The input signal is high-pass filtered to isolate high-frequency crackle transients:
$$y(n) = 0.56 \cdot \left( y(n-1) + x(n) - x(n-1) \right)$$

### TKEO Operator
The non-linear energy operator $\Psi[\cdot]$ is computed:
$$\Psi[y(n)] = y^2(n-1) - y(n) y(n-2)$$

### Spike Density Tracking
A threshold is set based on the rolling mean TKEO value:
$$T_{tkeo}(n) = 15.0 \cdot \mu_{\Psi}(n)$$
where $\mu_{\Psi}(n) = 0.999 \cdot \mu_{\Psi}(n-1) + 0.001 \cdot |\Psi[y(n)]|$. If $|\Psi[y(n)]| > T_{tkeo}(n)$, a crackle spike is recorded.

The density of spikes is averaged recursively:
$$D_{spike}(n) = 0.9999 \cdot D_{spike}(n-1) + 0.0001 \cdot \mathbb{I}_{spike}(n)$$
$$\text{CII}(n) = \text{clamp}\left( D_{spike}(n) \cdot 500, 0.0, 1.0 \right)$$
The CII is used to dynamically scale up the noise subtraction target weights in the treble band during crackle bursts, leaving the audio clear when the vinyl surface is clean.

---

## 5. Frequency-Dependent Protection Shelf

To safeguard low-end bass slam and high-end transient "shimmer", the suppression gain scaling is modified based on frequency-dependent weights:

$$\hat{G}(k, l) = 1 - (1 - G(k, l)) \cdot W_{freq}(k) \cdot W_{band}(k, l) \cdot W_{strength}$$

### Frequency Shelf $W_{freq}(k)$
- **Bass Protection ($f < 200\text{Hz}$):** $W_{freq} = 0.3$ (Protects kick drums and bass lines).
- **Core Crackle Band ($2\text{kHz} - 8\text{kHz}$):** $W_{freq} = 1.5$ (Focuses maximum suppression on wear surface noise).
- **Upper Hiss Band ($8\text{kHz} - 12\text{kHz}$):** $W_{freq} = 0.6$ (Protects vocal sibilance).
- **Air Protection ($f > 12\text{kHz}$):** $W_{freq} = 0.15$ (Protects cymbal shimmer and extreme high detail).

### Dynamic Band Weight $W_{band}(k, l)$
The high frequencies ($f > 4\text{kHz}$) are weighted dynamically by the TKEO Crackle Intensity Index (CII):
$$W_{band}(k, l) = 1.5 + \text{CII}(l) \cdot 1.0$$
This increases suppression from $1.5\text{x}$ to $2.5\text{x}$ as crackle intensity spikes.

---

## 6. Spectral Flux Transient Protection

To prevent the suppression algorithm from clipping sudden musical onsets (e.g., drum hits), Spectral Flux is tracked:
$$SF(l) = \sum_{k=0}^{M-1} \max\left( |Y(k, l)| - |Y(k, l-1)|, 0 \right)$$
$$\mu_{SF}(l) = 0.95 \cdot \mu_{SF}(l-1) + 0.05 \cdot SF(l)$$

If $SF(l) > 2.0 \cdot \mu_{SF}(l)$ and $SF(l) > 0.01$, a transient onset is detected. The system sets a **transient hold counter** of 4 frames. During these frames, the subtraction strength is attenuated by $60\%$ (scaled by $0.4$) to let the musical attack pass completely unaffected.
