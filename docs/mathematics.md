# Groove DSP Mathematical Documentation

Groove DSP employs a multi-stage real-time audio restoration pipeline designed specifically for vinyl playback on Raspberry Pi 5. Surface click/pop restoration and spectral noise reduction are performed in **orthonormal Mid/Side ($L \pm R$) coordinates** by the Rust LADSPA plugin (`svnr` **v2.3.0**).

---

## 1. Orthonormal Mid/Side ($L \pm R$) Groove Decomposition

In a $45^\circ/45^\circ$ stereo LP groove, lateral stylus motion ($L + R$) carries centered bass, percussion, and vocals, whereas vertical stylus motion ($L - R$) carries stereo ambience alongside disproportionate pinch-effect distortion, asymmetric single-wall dust clicks, and uncorrelated surface hiss.

Incoming stereo samples are mapped via the self-inverse Hadamard transform prior to lookahead buffering, time-domain AR/LSAR restoration, and STFT OM-LSA denoising:
$$M(n) = \frac{L(n) + R(n)}{\sqrt{2}}, \qquad S(n) = \frac{L(n) - R(n)}{\sqrt{2}}$$
and decoded identically after overlap-add synthesis:
$$L_{\text{out}}(n) = \frac{M_{\text{out}}(n) + S_{\text{out}}(n)}{\sqrt{2}}, \qquad R_{\text{out}}(n) = \frac{M_{\text{out}}(n) - S_{\text{out}}(n)}{\sqrt{2}}$$
Because $H^T H = I$, unity processing is bit-transparent and gain changes on $M$ and $S$ never shift the phantom center image.

---

## 2. Rolling Autoregressive (`AR(24)`) Click Detection & `LSAR` Interpolation

Time-domain impulsive defects (dust clicks, pops) are detected and reconstructed across a rolling context buffer (`[256 repaired past | 512 active hop | 144 future lookahead]`), eliminating hop-boundary blind spots with zero additional latency (`1168` samples total at 48 kHz / 128-frame period).

### Linear-Prediction Innovation Residual

A 24-pole predictor $a_0 = 1, a_1, \dots, a_{24}$ is estimated on Hann-windowed, outlier-bounded signal blocks using double-precision **Levinson-Durbin** recursion ($|k_m| \le 0.9995$ guaranteeing minimum-phase stability). Forward and backward innovation residuals are evaluated:
$$e_f(n) = \sum_{j=0}^{24} a_j x(n - j), \qquad e_b(n) = \sum_{j=0}^{24} a_j x(n + j)$$
Because musical harmonics and hi-hat resonances are predictable ($20\text{–}30\text{ dB}$ prediction gain) while physical groove impulses are not, clicks stand out sharply in $e_f(n)$.

### Outlier-Proof Local Scale & Side-to-Mid Cueing

Each window is partitioned into 32-sample ($0.67\text{ ms}$) sub-blocks; local scale $\sigma_e(n)$ is taken as the **median of 7 surrounding sub-block RMS values**:
- **Musical step onsets** elevate $\ge 4$ of 7 sub-blocks, so $\sigma_e(n)$ rises immediately with the attack (zero false triggers on drums/transients).
- **Clicks/pops** contaminate only $1\text{–}2$ sub-blocks, so $\sigma_e(n)$ is uncorrupted (zero self-masking).
- **Asymmetric M/S thresholds:** Side ($S$) uses higher sensitivity ($4.8 - 1.6\,d$) and cues Mid ($M$, bounded $\ge 5.05\,\sigma_e$ on loud passages, lowering in quiet passages $< -29\text{ dBFS}$).

### Amplitude-Adaptive MMSE Splice Horizon & Two-Pass Banded-$LDL^T$ LSAR

For a cantilever impulse decaying as $A e^{-k/\tau}$, replacing samples past the point where the tail drops below $\sigma_e$ discards clean music. The splice tail length is set by the MMSE crossover law:
$$L_{\text{tail}}^* = \text{clamp}\!\left(\text{round}\!\left(3.8 \ln\frac{|e_f(n)|}{\sigma_e(n)}\right),\; 4,\; 18\right)$$
extended dynamically if backward innovation $|e_b(m)| > 5\,\sigma_e(m)$ indicates a wide pop.

Unknown gap samples $\mathbf{x}_u \in \mathbb{R}^m$ ($m \le 128$) are reconstructed by minimizing total innovation energy (Godsill & Rayner 1998; Janssen et al. 1986):
$$\min_{\mathbf{x}_u} \sum_{n=s}^{e+P} \left(\sum_{j=0}^{P} a_j x(n - j)\right)^2 \quad \Longrightarrow \quad \mathbf{B}\,\mathbf{x}_u = -\mathbf{c}$$
where $B_{i,k} = b_{|i-k|}$ with $b_d = \sum_{j=0}^{P-d} a_j a_{j+d}$ is symmetric positive-definite banded Toeplitz (half-bandwidth $P = 24$), solved in $O(m P^2)$ via banded $LDL^T$ factorization. A **second pass** refits $a_1 \dots a_{24}$ on the declicked waveform and re-solves $\mathbf{B}\mathbf{x}_u = -\mathbf{c}$ to remove any bias from large pops.

---

## 3. STFT Analysis / Synthesis & Bounded IMCRA Noise Tracking

- **STFT:** $N = 1024$, hop $R = 512$ (50% overlap), periodic sqrt-Hann analysis and synthesis windows satisfying exact COLA ($\sum_l w^2(n - lR) = 1$).
- **Bounded IMCRA:** Tracks per-bin noise variance $\lambda_d(k, l)$ separately on Mid and Side over two $188$-hop ($\approx 4.0\text{ s}$) minimum sub-windows, weighted by continuous Signal Presence Probability (SPP) with hard freeze $\alpha_{d,\text{slow}} = 1.0$ during music and `port_adapt`-controlled tracking in noise. When seeded from a learned lead-in fingerprint (`FINGERPRINT_VERSION = 3`), $\lambda_d(k, l)$ is bounded within realistic LP surface-drift limits around the seed so long sustained musical notes can never inflate the noise model.

---

## 4. Optimally-Modified Log-Spectral Amplitude (`OM-LSA`) Gain & `G_min` Floor

Stationary groove hiss is suppressed using **Cohen & Berdugo (2001) OM-LSA** paired with **Ephraim & Malah (1985) MMSE-LSA**.

### MMSE-LSA Estimator

With a posteriori SNR $\gamma(k, l) = |Y(k, l)|^2 / \lambda_d(k, l)$, decision-directed a priori SNR $\xi(k, l)$ ($\alpha_{dd} = 0.92$), and $v(k, l) = \frac{\xi(k, l)}{1 + \xi(k, l)}\gamma(k, l)$:
$$G_{\text{LSA}}(k, l) = \frac{\xi(k, l)}{1 + \xi(k, l)} \exp\!\left(\frac{1}{2} E_1(v(k, l))\right)$$
where $E_1(v) = \int_v^\infty \frac{e^{-t}}{t}\,dt$ is evaluated via rational/Padé approximations.

### Two-Scale SPP & Log-Domain Gain Floor

Using a 5-bin local average $\bar{\xi}(k, l)$ and global midband SNR $\xi_{\text{glob}}(l)$ to suppress isolated $\chi^2$ noise peaks during quiet passages, signal presence probability $p(k, l) \in [0, 1]$ weights $G_{\text{LSA}}$ and the spectral gain floor $G_{\min}(k, l)$ in the log domain:
$$G(k, l) = \left[G_{\text{LSA}}(k, l)\right]^{p(k, l)} \cdot \left[G_{\min}(k, l)\right]^{1 - p(k, l)}$$
- **Asymmetric M/S floor depth:** At restoration level $s \in [0, 1]$, floor depth scales smoothly up to $20s + 4s\cdot g_{\text{sil}}\text{ dB}$ on Mid and **$25s + 5s\cdot g_{\text{sil}}\text{ dB}$ on Side** ($1.25\times$ deeper dB suppression on vertical groove hiss).
- **Smooth cosine frequency weighting:** Flat across $800\text{ Hz}–10\text{ kHz}$ (eliminating artificial $2–8\text{ kHz}$ spectral tilt), cosine-tapered below $150\text{ Hz}$ ($0.35\times$) to preserve bass warmth and above $10\text{ kHz}$ ($0.70\times$) to retain air while still suppressing HF hiss.
- **Asymmetric temporal gain hold:** Fast downward entry into pauses ($\approx 80\text{ ms}$) with slow upward hold ($0.98/0.02$) on low-SPP noise bins prevents musical-noise modulation.

---

## 5. Benchmark Summary (`v2.2.2` → `v2.3.0`, Raspberry Pi 5 Cortex-A76)

Measured on the deterministic `ref_nearnew.wav` synthetic ground-truth suite (`seed = 42`) and a 2-channel $45^\circ$-groove-wall stereo suite:

| Metric | `v2.2.2` (L50 / L77) | `v2.3.0` (L50 / L77) | Improvement |
| :--- | :--- | :--- | :--- |
| **Median click attenuation** | `5.22` / `5.22 dB` | **`8.46` / `8.45 dB`** | **+3.24 dB** |
| **Loud clicks (`-3 dBFS`) median / `≥10 dB`** | `7.0 dB` (`3/15`) | **`16.4 dB` (`15/15`)** | **+9.4 dB (100% ≥10 dB)** |
| **Medium clicks (`-9 dBFS`) median / `≥10 dB`** | `6.8 dB` (`2/15`) | **`11.4 dB` (`9/15`)** | **+4.6 dB (4.5× count)** |
| **45°-wall stereo Side hiss drop** | `5.07 dB` | **`15.08 dB`** | **+10.01 dB** |
| **45°-wall stereo clicks fixed (`≥3 dB` / `≥10 dB`)** | `40/60` / `12/60` | **`43/60` / `21/60`** | **+3 / +9 clicks** |
| **Inter-track pause `H_gate` hiss drop** | `1.96` / `3.20 dB` | **`7.99` / `10.69 dB`** | **3.3–4.1× deeper** |
| **`B_tilt` (2–8 kHz slope, guard `\|x\| < 1.5`)** | `-0.780` / `-1.201` | **`-0.032` / `-0.046`** | **Ruler-flat treble** |
| **`A_pres` min (onset preservation, guard `≥0.90`)** | `0.643` / `0.630` | **`0.930` (PASS) / `0.865`** | **Passes L50 onset guard** |
| **`O_sup` clean music eaten** | `0.123` / `0.147` | **`0.089` / `0.088`** | **−38% less music eaten** |
| **`L_loud` loudness shift** | `-0.25` / `-0.37 dB` | **`-0.05` / `-0.05 dB`** | **Virtually zero loss** |
| **RT CPU (`128`-sample frame @ 48 kHz)** | `~28 µs` (`1.1%`) | **`~34 µs` (`1.3%`)** | **98.7% RT margin** |
