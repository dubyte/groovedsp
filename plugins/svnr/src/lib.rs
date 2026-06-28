#![allow(
    non_camel_case_types,
    clippy::too_many_arguments,
    clippy::collapsible_if,
    clippy::manual_range_contains,
    clippy::manual_memcpy,
    clippy::needless_range_loop,
    clippy::manual_clamp,
    clippy::excessive_precision,
    dead_code
)]

use rustfft::{FftPlanner, num_complex::Complex32};
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::io::{Read, Write};
use std::slice;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

// ============================================================================
// Constants and LADSPA Port Indices
// ============================================================================
const SVNR_INPUT_L: usize = 0;
const SVNR_INPUT_R: usize = 1;
const SVNR_OUTPUT_L: usize = 2;
const SVNR_OUTPUT_R: usize = 3;
const SVNR_BYPASS: usize = 4;
const SVNR_LEARN: usize = 5;
const SVNR_STRENGTH: usize = 6;
const SVNR_FLOOR: usize = 7;
const SVNR_CLICK: usize = 8;
const SVNR_CRACKLE: usize = 9;
const SVNR_GAIN: usize = 10;
const SVNR_ADAPT: usize = 11;

const FFT_SIZE: usize = 1024;
const HOP_SIZE: usize = 512;
const BINS: usize = FFT_SIZE / 2 + 1; // 513 frequency bins (DC to Nyquist)
const FINGERPRINT_VERSION: u32 = 2;

// ============================================================================
// MCRA (Minima Controlled Recursive Averaging) Constants
// At 48kHz and 512-sample hop size, 1 frame ≈ 10.67ms.
// Plugin version — embedded in LADSPA label for runtime identification.
// Bump when verified changes are deployed. Matches Cargo.toml major.minor.
const VERSION: &str = "2.2.1";
// ============================================================================
const MCRA_HALF_WINDOW: usize = 47;

// Static sqrt-Hann COLA window — computed once, shared across all plugin instances.
static WINDOW: OnceLock<Vec<f32>> = OnceLock::new();
const MCRA_ALPHA_S: f32 = 0.92; // Power spectrum recursive smoothing factor
const MCRA_DELTA: f32 = 2.5; // Signal presence decision threshold (ratio)
const MCRA_ALPHA_D_SLOW: f32 = 1.0; // FREEZE tracking (alpha = 1.0) when music is detected
const MCRA_ALPHA_D_FAST: f32 = 0.85; // Faster tracker update speed when silent/noise-only

const V_MAX: f32 = 20.0;
const LUT_STEPS: usize = 200;

// Precalculated Look-Up Table (LUT) for the confluent hypergeometric function factor
// M(a; b; v) used in Ephraim-Malah gain calculation to avoid expensive math per bin.
const M_V_LUT: [f32; 201] = [
    1.000000, 1.049385, 1.097581, 1.144644, 1.190627, 1.235582, 1.279556, 1.322592, 1.364734,
    1.406022, 1.446491, 1.486179, 1.525117, 1.563338, 1.600871, 1.637745, 1.673985, 1.709618,
    1.744666, 1.779153, 1.813100, 1.846527, 1.879453, 1.911897, 1.943876, 1.975406, 2.006503,
    2.037183, 2.067459, 2.097344, 2.126853, 2.155996, 2.184785, 2.213233, 2.241349, 2.269143,
    2.296626, 2.323806, 2.350692, 2.377294, 2.403619, 2.429674, 2.455468, 2.481008, 2.506300,
    2.531350, 2.556167, 2.580754, 2.605119, 2.629266, 2.653202, 2.676931, 2.700458, 2.723789,
    2.746928, 2.769879, 2.792646, 2.815234, 2.837647, 2.859889, 2.881963, 2.903873, 2.925622,
    2.947214, 2.968653, 2.989940, 3.011080, 3.032075, 3.052928, 3.073642, 3.094219, 3.114663,
    3.134975, 3.155159, 3.175215, 3.195148, 3.214959, 3.234650, 3.254223, 3.273680, 3.293024,
    3.312256, 3.331378, 3.350393, 3.369301, 3.388104, 3.406805, 3.425404, 3.443905, 3.462307,
    3.480612, 3.498823, 3.516940, 3.534965, 3.552899, 3.570744, 3.588501, 3.606170, 3.623755,
    3.641255, 3.658672, 3.676006, 3.693260, 3.710435, 3.727530, 3.744548, 3.761490, 3.778356,
    3.795147, 3.811865, 3.828510, 3.845084, 3.861586, 3.878019, 3.894383, 3.910679, 3.926907,
    3.943069, 3.959166, 3.975197, 3.991164, 4.007068, 4.022909, 4.038689, 4.054407, 4.070065,
    4.085663, 4.101202, 4.116682, 4.132105, 4.147470, 4.162779, 4.178032, 4.193230, 4.208373,
    4.223462, 4.238498, 4.253480, 4.268410, 4.283289, 4.298115, 4.312891, 4.327617, 4.342293,
    4.356920, 4.371498, 4.386027, 4.400509, 4.414943, 4.429331, 4.443671, 4.457966, 4.472216,
    4.486420, 4.500579, 4.514695, 4.528766, 4.542794, 4.556778, 4.570720, 4.584620, 4.598478,
    4.612294, 4.626069, 4.639804, 4.653498, 4.667151, 4.680765, 4.694340, 4.707875, 4.721372,
    4.734831, 4.748251, 4.761634, 4.774979, 4.788287, 4.801558, 4.814793, 4.827991, 4.841154,
    4.854281, 4.867372, 4.880429, 4.893451, 4.906438, 4.919391, 4.932310, 4.945195, 4.958047,
    4.970866, 4.983652, 4.996405, 5.009126, 5.021814, 5.034471, 5.047096, 5.059690, 5.072252,
    5.084783, 5.097284, 5.109754,
];

// ============================================================================
// DSP Algorithms: Ephraim-Malah MMSE-STSA Gain Computation
// Maps the input a priori SNR (xi) and a posteriori SNR (gamma) to the
// optimal spectral suppression gain using the confluent hypergeometric lookup.
// ============================================================================
fn ephraim_malah_gain(xi: f32, gamma: f32) -> f32 {
    let v = (xi / (1.0 + xi)) * gamma;
    let m_v = if v <= 1e-5 {
        1.0
    } else if v >= V_MAX {
        2.0 * (v / std::f32::consts::PI).sqrt()
    } else {
        let idx_f = v * (LUT_STEPS as f32) / V_MAX;
        let idx = idx_f.floor() as usize;
        if idx >= LUT_STEPS {
            M_V_LUT[LUT_STEPS]
        } else {
            let frac = idx_f - (idx as f32);
            M_V_LUT[idx] * (1.0 - frac) + M_V_LUT[idx + 1] * frac
        }
    };

    if gamma < 1e-6 {
        return 0.0;
    }
    let sqrt_pi_2 = 0.886226925_f32;
    let g = sqrt_pi_2 * v.sqrt() / gamma * m_v;
    g.clamp(0.0, 1.0)
}

// ============================================================================
// WLP (Warped Linear Prediction) Click Detector
// Replaces TKEO with linear prediction residual analysis.
// Musical transients are partially predictable from context (harmonics, envelope);
// mechanical clicks are genuinely unpredictable impulses. By thresholding on both
// error magnitude AND non-Gaussianity (local kurtosis), WLP distinguishes clicks
// from percussive attacks that TKEO falsely triggered on.
//
// ponytail: fixed p=8 LMS-adapted predictor. Full Levinson-Durbin block fit
// would improve prediction gain by ~1.5dB; add if false positives persist.
// ============================================================================
const WLP_ORDER: usize = 8;

struct WlpDetector {
    history: [f32; WLP_ORDER],
    history_idx: usize,
    coeffs: [f32; WLP_ORDER],
    err_hist: [f32; 16],
    err_hist_idx: usize,
    err_hist_fill: usize,
    mean_abs_error: f32,
    alpha_mean: f32,
    pub cii: f32, // Crackle Intensity Index [0.0, 1.0]
    spike_density: f32,
    alpha_spike: f32,
}

impl WlpDetector {
    fn new(sample_rate: u32) -> Self {
        Self {
            history: [0.0; WLP_ORDER],
            history_idx: 0,
            coeffs: [0.0; WLP_ORDER],
            err_hist: [0.0; 16],
            err_hist_idx: 0,
            err_hist_fill: 0,
            mean_abs_error: 0.0001,
            alpha_mean: 1.0 - (48.0 / sample_rate as f32).max(0.0001).min(1.0),
            cii: 0.0,
            spike_density: 0.0,
            alpha_spike: 1.0 - (4.8 / sample_rate as f32).max(0.00001).min(1.0),
        }
    }

    fn process(&mut self, x: f32) -> bool {
        let x_clamped = x.clamp(-10.0, 10.0);

        // Linear prediction: pred = Σ coeffs[i] * history[(idx-1-i) % ORDER]
        let mut pred = 0.0_f32;
        let mut j = (self.history_idx + WLP_ORDER - 1) % WLP_ORDER;
        for i in 0..WLP_ORDER {
            pred += self.coeffs[i] * self.history[j];
            j = (j + WLP_ORDER - 1) % WLP_ORDER;
        }

        let err = x_clamped - pred;
        let abs_err = err.abs();

        // Update error history for kurtosis estimation
        self.err_hist[self.err_hist_idx] = err;
        self.err_hist_idx = (self.err_hist_idx + 1) % 16;
        if self.err_hist_fill < 16 {
            self.err_hist_fill += 1;
        }

        // Running mean absolute error
        self.mean_abs_error =
            self.alpha_mean * self.mean_abs_error + (1.0 - self.alpha_mean) * abs_err;

        // Non-Gaussianity check: local kurtosis of prediction errors.
        // Mechanical clicks → isolated impulse errors (kurtosis ≫ 3).
        // Musical transients → structured correlated errors (kurtosis ~ 3).
        // Gate: cheap magnitude test short-circuits before the f64 kurtosis loop.
        let n = self.err_hist_fill.min(16);
        let is_spike = n >= 8 && abs_err > 10.0 * self.mean_abs_error && abs_err > 0.0001 && {
            let mut m2 = 0.0_f64;
            let mut m4 = 0.0_f64;
            for i in 0..n {
                let e = self.err_hist[i] as f64;
                m2 += e * e;
                m4 += e * e * e * e;
            }
            m2 /= n as f64;
            m4 /= n as f64;
            let kurt = if m2 > 1e-20 { m4 / (m2 * m2) } else { 0.0 };
            kurt > 8.0
        };

        // LMS coefficient update (normalized step size)
        let mu = 0.001 / (1.0 + pred * pred);
        let mut j = (self.history_idx + WLP_ORDER - 1) % WLP_ORDER;
        for i in 0..WLP_ORDER {
            self.coeffs[i] += mu * err * self.history[j];
            self.coeffs[i] = self.coeffs[i].clamp(-4.0, 4.0);
            j = (j + WLP_ORDER - 1) % WLP_ORDER;
        }

        // Update history buffer
        self.history[self.history_idx] = x_clamped;
        self.history_idx = (self.history_idx + 1) % WLP_ORDER;

        // CII tracking (same interface as TKEO)
        let spike_val = if is_spike { 1.0_f32 } else { 0.0_f32 };
        self.spike_density =
            self.alpha_spike * self.spike_density + (1.0 - self.alpha_spike) * spike_val;
        self.cii = (self.spike_density * 500.0).clamp(0.0, 1.0);

        is_spike
    }
}

// ============================================================================
// Minima Controlled Recursive Averaging (MCRA) State Machine
// Automatically tracks the noise floor envelope dynamically per bin during active playback.
// Uses two overlapping observation sub-windows to monitor local minima.
// ============================================================================
struct McraState {
    p_smooth: Vec<f32>,
    noise_est: Vec<f32>,
    min_buf_a: Vec<f32>,
    min_buf_b: Vec<f32>,
    min_counter: usize,
    initialized: bool,
    xi_rough_prev: Vec<f32>,
    p_smooth_prev: Vec<f32>,
}

impl McraState {
    fn new() -> Self {
        Self {
            p_smooth: vec![1e-10; BINS],
            noise_est: vec![1e-10; BINS],
            min_buf_a: vec![f32::MAX; BINS],
            min_buf_b: vec![f32::MAX; BINS],
            min_counter: 0,
            initialized: false,
            xi_rough_prev: vec![0.0; BINS],
            p_smooth_prev: vec![0.0; BINS],
        }
    }

    /// Pre-seeds MCRA from a computed static lead-in groove fingerprint
    fn seed_from_profile(&mut self, noise_profile: &[f32]) {
        let bias = 4.0 / std::f32::consts::PI; // Rayleigh moment correction, ≈1.273
        for i in 0..BINS {
            let power = noise_profile[i] * noise_profile[i];
            self.noise_est[i] = power.max(1e-15) * bias;
            self.p_smooth[i] = power.max(1e-15) * bias;
            self.min_buf_a[i] = power.max(1e-15) * bias;
            self.min_buf_b[i] = power.max(1e-15) * bias;
        }
        self.initialized = true;
        self.min_counter = 0;
    }

    /// Processes a single FFT frame magnitude spectrum.
    fn update(&mut self, magnitudes: &[f32]) {
        for i in 0..BINS {
            let power = magnitudes[i] * magnitudes[i];
            // Exponential smoothing of the signal power spectrum
            self.p_smooth[i] = MCRA_ALPHA_S * self.p_smooth[i] + (1.0 - MCRA_ALPHA_S) * power;

            // Track minimum in current accumulating half-window
            if self.p_smooth[i] < self.min_buf_b[i] {
                self.min_buf_b[i] = self.p_smooth[i];
            }
        }

        self.min_counter += 1;
        if self.min_counter >= MCRA_HALF_WINDOW {
            // Rotate buffers: A receives B's minimum, B resets to current smoothed power
            for i in 0..BINS {
                self.min_buf_a[i] = self.min_buf_b[i];
                self.min_buf_b[i] = self.p_smooth[i];
            }
            self.min_counter = 0;
            if !self.initialized {
                self.initialized = true;
            }
        }

        if !self.initialized {
            // Bootstrap: copy smoothed spectrum as preliminary noise estimate
            for i in 0..BINS {
                self.noise_est[i] = self.p_smooth[i].max(1e-15);
            }
            return;
        }

        // IMCRA Two-Pass SPP Computation
        let mut p_rough = vec![0.0; BINS];
        for i in 0..BINS {
            let p_min = self.min_buf_a[i].min(self.min_buf_b[i]).max(1e-15);
            let power = magnitudes[i] * magnitudes[i];

            // Rough a posteriori SNR (relative to long-term minimum)
            let gamma_rough = power / p_min;

            // Decision-directed a priori SNR for rough SPP
            let xi_rough = 0.92 * self.xi_rough_prev[i] + 0.08 * (gamma_rough - 1.0).max(0.0);
            self.xi_rough_prev[i] = xi_rough;

            // SPP variant: more conservative noise tracking than canonical IMCRA.
            // For vinyl restoration this prevents sustained tones from being absorbed
            // into the noise estimate. Canonical formula (Cohen 2003, Eq. 7):
            //   p = 1/(1 + (1+ξ)·exp(−v))
            let v_rough = (xi_rough / (1.0 + xi_rough)) * gamma_rough;
            p_rough[i] = 1.0 - (1.0 / (1.0 + xi_rough)) * (-v_rough).exp();
            p_rough[i] = p_rough[i].clamp(0.0, 1.0);
        }

        // Frequency smoothing of rough SPP -> refined SPP
        let mut p_refined = vec![0.0; BINS];
        for i in 0..BINS {
            let mut sum = p_rough[i];
            let mut count = 1.0;
            if i > 0 {
                sum += p_rough[i - 1];
                count += 1.0;
            }
            if i < BINS - 1 {
                sum += p_rough[i + 1];
                count += 1.0;
            }
            p_refined[i] = sum / count;
            p_refined[i] = 0.9 * self.p_smooth_prev[i] + 0.1 * p_refined[i];
            self.p_smooth_prev[i] = p_refined[i];
        }

        // Apply refined SPP to compute updated noise power per bin
        for i in 0..BINS {
            let spp = p_refined[i];

            // H5 (MCRA freeze): lock noise estimate at α_d=1.0 when music
            // is present. Prevents sustained notes from being absorbed into
            // the noise floor over time.
            // locks the noise estimate at the learned lead-in level so MMSE gain
            // works as designed — suppressing relative to actual noise, not creeping
            // up during music. Rung (i): retune a constant.
            let alpha_d = MCRA_ALPHA_D_SLOW * spp + MCRA_ALPHA_D_FAST * (1.0 - spp);

            let power = magnitudes[i] * magnitudes[i];
            self.noise_est[i] = alpha_d * self.noise_est[i] + (1.0 - alpha_d) * power;
            self.noise_est[i] = self.noise_est[i].max(1e-15);
        }
    }

    #[inline]
    fn noise_magnitude(&self, i: usize) -> f32 {
        self.noise_est[i].sqrt()
    }
}

// ============================================================================
// Per-Bin Channel Gain Application
// Applies Ephraim-Malah MMSE gain with noise masking, decision-directed SNR,
// spectral floor, and temporal gain smoothing for a single frequency bin.
// ============================================================================
#[inline]
fn apply_bin_gain(
    mag: f32,
    fft_re: f32,
    fft_im: f32,
    noise_val: f32,
    prev_clean_mag: &mut f32,
    alpha: f32,
    floor_val: f32,
) -> (f32, f32) {
    if noise_val <= 0.0 {
        *prev_clean_mag = mag;
        return (fft_re, fft_im);
    }

    let noise_sq = noise_val * noise_val + 1e-10;
    let signal_sq = mag * mag;
    let mut gamma = signal_sq / noise_sq;

    // Noise Masking Threshold: bypass suppression for bins where signal
    // dominates noise by >20dB — these bins need no cleaning.
    if noise_sq < signal_sq * 0.01 {
        let ratio = noise_sq / (signal_sq * 0.01);
        gamma = gamma.max(1000.0 * (1.0 - ratio));
    }

    // DD a priori SNR: blends previous-frame clean magnitude with current
    // instantaneous SNR. α_dd=0.92 (was 0.98): faster transient tracking.
    // At 0.98, the tracker needs ~50 frames (133ms) to reach 63% of a new
    // onset level — that smears transients (A_pres min 0.77). At 0.92,
    // ~12 frames (32ms) — 4× faster. Risk: slightly noisier noise estimate.
    // Predicted: A_pres min↑; guard O_sup, M_noise, B_tilt.
    let alpha_dd = 0.92;
    let prev_clean_sq = *prev_clean_mag * *prev_clean_mag;
    let xi = alpha_dd * (prev_clean_sq / noise_sq) + (1.0 - alpha_dd) * (gamma - 1.0).max(0.0);

    let em_gain_raw = ephraim_malah_gain(xi, gamma);
    let em_gain = (1.0 - (1.0 - em_gain_raw) * alpha).clamp(0.0, 1.0);

    let min_floor = noise_val * floor_val;
    let clean_mag = (mag * em_gain).max(min_floor).min(mag);
    *prev_clean_mag = clean_mag;

    let target_gain = clean_mag / mag.max(1e-6);

    (fft_re * target_gain, fft_im * target_gain)
}

/// Symmetry heuristic: reject gaps where the slope on both sides differs
/// by more than 2.5× (attack ≫ decay = musical transient, not a click).
/// Mechanical clicks are symmetric Dirac-like impulses; musical transients
/// have fast attack + slow exponential decay.
#[inline]
fn apply_symmetry_reject(block: &[f32; HOP_SIZE], repaired: &mut [bool]) {
    // ponytail: fixed k=4 slope window. Larger windows (k=8) capture
    // more context but risk false symmetry on vibrato/slurs; tune if needed.
    const SYM_K: usize = 4;
    let mut n = 1;
    while n < HOP_SIZE - 2 {
        if repaired[n] {
            let gap_start = n;
            let mut gap_end = n;
            while gap_end < HOP_SIZE - 2 && repaired[gap_end] {
                gap_end += 1;
            }
            gap_end -= 1;

            let left_slope = if gap_start > SYM_K {
                Some((block[gap_start - 1] - block[gap_start - 1 - SYM_K]).abs())
            } else {
                None // block boundary — can't measure left side
            };
            let right_slope = if gap_end + 1 + SYM_K < HOP_SIZE {
                Some((block[gap_end + 1 + SYM_K] - block[gap_end + 1]).abs())
            } else {
                None // block boundary — can't measure right side
            };

            // Ratio check: if one slope < 0.4× the other, it's asymmetric.
            // Only compute when BOTH sides are measurable. If either side is
            // None (block boundary), we can't judge → keep the repair.
            let is_asymmetric = match (left_slope, right_slope) {
                (Some(l), Some(r)) => {
                    let min_s = l.min(r);
                    let max_s = l.max(r);
                    // Both effectively zero (flat signal) → can't judge → keep
                    max_s > 1e-10 && (min_s / max_s) < 0.4
                }
                _ => false, // boundary → can't measure both sides → keep
            };

            if is_asymmetric {
                for i in gap_start..=gap_end {
                    repaired[i] = false;
                }
            }

            n = gap_end + 1;
        } else {
            n += 1;
        }
    }
}

#[inline]
fn apply_wlp_repair(
    block: &mut [f32; HOP_SIZE],
    repaired: &mut [bool],
    click_sense: f32,
    crackle_sense: f32,
) {
    if click_sense <= 0.0 && crackle_sense <= 0.0 {
        repaired.fill(false);
        return;
    }

    // Click/crackle thresholds: half-sensitivity curve.
    // At max sensitivity (s=1.0), threshold = 6.0 instead of linear ramp's 0.01,
    // preventing false triggers on musical transients.
    let click_threshold = if click_sense > 0.0 {
        12.0 * (1.0 - 0.5 * click_sense).max(0.01)
    } else {
        f32::MAX
    };
    let crackle_threshold = if crackle_sense > 0.0 {
        5.0 * (1.0 - 0.5 * crackle_sense).max(0.01)
    } else {
        f32::MAX
    };

    repaired.fill(false);

    // Crest-factor guard: if repair crushes a block with crest >7 by >30%,
    // blend 40% back toward the block mean to preserve musical punch.
    // With the kurtosis gate in WLP, this is now a safety net.
    let pre_sq: f32 = block.iter().map(|x| x * x).sum();
    let pre_rms = (pre_sq / HOP_SIZE as f32).sqrt();
    let pre_peak = block.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
    let crest_before = if pre_rms > 1e-10 {
        pre_peak / pre_rms
    } else {
        1.0
    };

    // ── WLP block-level detection ──
    // Fit a p=8 linear predictor via autocorrelation + Levinson-Durbin,
    // then threshold on prediction error (replaces HPF + TKEO).
    // LP prediction error separates musical transients (partially predictable
    // from harmonic context) from mechanical clicks (genuinely unpredictable).
    const LP_ORDER: usize = 8;
    let mut r = [0.0_f64; LP_ORDER + 1];
    for lag in 0..=LP_ORDER {
        let mut acc = 0.0_f64;
        let count = HOP_SIZE - lag;
        for n in lag..HOP_SIZE {
            acc += (block[n] as f64) * (block[n - lag] as f64);
        }
        r[lag] = acc / (count as f64).max(1.0);
    }

    // Levinson-Durbin recursion (p=8)
    let mut a = [0.0_f64; LP_ORDER + 1];
    a[0] = 1.0;
    let mut e = r[0];
    for k in 1..=LP_ORDER {
        let mut lambda = r[k];
        for j in 1..k {
            lambda -= a[j] * r[k - j];
        }
        lambda /= e.max(1e-20);
        let mut a_new = [0.0_f64; LP_ORDER + 1];
        a_new[0] = 1.0;
        for j in 1..k {
            a_new[j] = a[j] - lambda * a[k - j];
        }
        a_new[k] = lambda;
        a = a_new;
        e *= 1.0 - lambda * lambda;
    }
    let mut coeffs = [0.0_f32; LP_ORDER];
    for i in 0..LP_ORDER {
        coeffs[i] = a[i + 1] as f32;
    }

    // Compute prediction error across the block
    let mut err_var = 1e-9_f64;
    let mut errors = [0.0_f32; HOP_SIZE];
    for n in LP_ORDER..HOP_SIZE {
        let mut pred = 0.0_f32;
        for i in 0..LP_ORDER {
            pred += coeffs[i] * block[n - 1 - i];
        }
        let err = block[n] - pred;
        errors[n] = err;
        err_var += (err as f64) * (err as f64);
    }
    err_var /= (HOP_SIZE - LP_ORDER) as f64;
    let err_rms = (err_var as f32).sqrt();

    // Pass 1: Detect clicks from prediction error
    for n in LP_ORDER..HOP_SIZE - 1 {
        let err_val = errors[n].abs();
        if err_val > click_threshold * err_rms && err_val > 1e-5_f32 {
            repaired[n] = true;
        } else if err_val > crackle_threshold * err_rms && err_val > 1e-6_f32 {
            let a = block[n - 1];
            let b = block[n];
            let c = block[n + 1];
            let min = a.min(b).min(c);
            let max = a.max(b).max(c);
            block[n] = a + b + c - min - max;
        }
    }

    // Pass 1.5: Dilate click detection (Guard Bands)
    let mut dilated = [false; HOP_SIZE];
    for n in 0..HOP_SIZE {
        if repaired[n] {
            let start = n.saturating_sub(3);
            let end = (n + 3).min(HOP_SIZE - 1);
            for i in start..=end {
                dilated[i] = true;
            }
        }
    }
    repaired.copy_from_slice(&dilated);

    // Pass 1.6: Symmetry heuristic — reject musical transients.
    // Mechanical clicks are symmetric impulses (attack ≈ decay); musical
    // transients have fast attack + slow exponential decay (asymmetric).
    apply_symmetry_reject(block, repaired);

    // Pass 2: Gap-wise Janssen Interpolation
    let mut n = 1;
    while n < HOP_SIZE - 2 {
        if repaired[n] {
            let start = n;
            let mut end = n;
            while end < HOP_SIZE - 2 && repaired[end] {
                end += 1;
            }
            end -= 1;

            // ── Gap-wise Janssen interpolation ──
            // Fit a joint AR model to known samples on both sides of the gap,
            // then iteratively fill (forward + backward passes) for a
            // phase-coherent, spectrally correct continuation.
            // Replaces Cubic Hermite which could leave audible spectral holes
            // on pops >5 samples.
            const JANSSEN_ITERS: usize = 3;
            let gap_len = end - start + 1;

            // Collect known-sample context for AR estimation (up to 2p each side)
            let ctx_before_start = start.saturating_sub(LP_ORDER * 2);
            let ctx_after_end = (end + 1 + LP_ORDER * 2).min(HOP_SIZE);
            let n_before = start - ctx_before_start;
            let n_after = ctx_after_end - (end + 1);

            // ponytail: skip Janssen for tiny gaps (≤3 samples) — linear is
            // indistinguishable and saves ~1k mul-adds per gap on dense crackle.
            if gap_len > 3 && n_before >= LP_ORDER && n_after >= LP_ORDER {
                // Enough context on both sides — estimate gap-local AR model
                let mut r = [0.0_f64; LP_ORDER + 1];
                for lag in 0..=LP_ORDER {
                    let mut acc = 0.0_f64;
                    let mut count = 0_usize;
                    // Before gap — pairs entirely in known region
                    for i in (ctx_before_start + lag)..start {
                        acc += (block[i] as f64) * (block[i - lag] as f64);
                        count += 1;
                    }
                    // After gap — pairs entirely in known region
                    let after_lo = end + 1 + lag;
                    for i in after_lo..ctx_after_end {
                        acc += (block[i] as f64) * (block[i - lag] as f64);
                        count += 1;
                    }
                    r[lag] = if count > 0 {
                        acc / count as f64
                    } else if lag == 0 {
                        1e-6
                    } else {
                        0.0
                    };
                }

                // Levinson-Durbin recursion
                let mut a = [0.0_f64; LP_ORDER + 1];
                a[0] = 1.0;
                let mut e = r[0];
                for k in 1..=LP_ORDER {
                    let mut lambda = r[k];
                    for j in 1..k {
                        lambda -= a[j] * r[k - j];
                    }
                    lambda /= e.max(1e-20);
                    lambda = lambda.clamp(-1.0, 1.0);
                    let mut anew = [0.0_f64; LP_ORDER + 1];
                    anew[0] = 1.0;
                    for j in 1..k {
                        anew[j] = a[j] - lambda * a[k - j];
                    }
                    anew[k] = lambda;
                    a = anew;
                    e *= 1.0 - lambda * lambda;
                }
                let mut ar = [0.0_f32; LP_ORDER];
                for i_ar in 0..LP_ORDER {
                    ar[i_ar] = a[i_ar + 1] as f32;
                }

                // Seed gap with linear interpolation for faster convergence
                let v0 = block[start - 1];
                let v1 = block[end + 1];
                for i in start..=end {
                    let t = (i - start + 1) as f32 / (gap_len + 1) as f32;
                    block[i] = v0 + t * (v1 - v0);
                }

                // Iterative bidirectional fill
                for _ in 0..JANSSEN_ITERS {
                    // Forward pass: predict from past neighbours
                    for i in start..=end {
                        let mut pred = 0.0_f32;
                        for k in 0..LP_ORDER {
                            pred += ar[k] * block[i - 1 - k];
                        }
                        block[i] = pred;
                    }
                    // Backward pass: predict from future neighbours
                    for i in (start..=end).rev() {
                        let mut pred = 0.0_f32;
                        for k in 0..LP_ORDER {
                            pred += ar[k] * block[i + 1 + k];
                        }
                        block[i] = pred;
                    }
                }
            } else {
                // Not enough context — fall back to linear interpolation
                let v0 = block[start - 1];
                let v1 = block[end + 1];
                for i in start..=end {
                    let t = (i - start + 1) as f32 / (gap_len + 1) as f32;
                    block[i] = v0 + t * (v1 - v0);
                }
            }
            n = end + 1;
        } else {
            n += 1;
        }
    }

    // Crest-factor guard (post-repair check)
    if crest_before > 7.0 {
        let sq: f32 = block.iter().map(|x| x * x).sum();
        let after_rms = (sq / HOP_SIZE as f32).sqrt();
        let after_peak = block.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        let crest_after = if after_rms > 1e-10 {
            after_peak / after_rms
        } else {
            1.0
        };
        if crest_after < crest_before * 0.7 {
            let mean = block.iter().sum::<f32>() / HOP_SIZE as f32;
            for x in block.iter_mut() {
                *x = 0.4 * mean + 0.6 * *x;
            }
        }
    }
}

// ============================================================================
// Path Helper Functions (Dynamic XDG Compliance)
// Ensures files are created and stored inside ~/.config/groovedsp
// ============================================================================
fn get_config_dir() -> String {
    let path = directories::ProjectDirs::from("", "", "groovedsp")
        .map(|dirs| dirs.config_dir().to_path_buf())
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
            std::path::PathBuf::from(format!("{}/.config/groovedsp", home))
        });
    let path_str = path.to_string_lossy().into_owned();
    let _ = std::fs::create_dir_all(&path_str);
    path_str
}

fn get_fingerprint_path() -> String {
    format!("{}/svnr_fingerprint.bin", get_config_dir())
}

fn get_status_path() -> String {
    format!("{}/svnr_status.json", get_config_dir())
}

// ============================================================================
// LADSPA Binding Types
// ============================================================================
type LADSPA_Data = f32;
type LADSPA_Properties = i32;
type LADSPA_PortDescriptor = i32;

const LADSPA_PROPERTY_REALTIME: LADSPA_Properties = 0x1;
const LADSPA_PORT_INPUT: LADSPA_PortDescriptor = 0x1;
const LADSPA_PORT_OUTPUT: LADSPA_PortDescriptor = 0x2;
const LADSPA_PORT_CONTROL: LADSPA_PortDescriptor = 0x4;
const LADSPA_PORT_AUDIO: LADSPA_PortDescriptor = 0x8;

type LADSPA_PortRangeHintDescriptor = i32;
const LADSPA_HINT_BOUNDED_BELOW: LADSPA_PortRangeHintDescriptor = 0x1;
const LADSPA_HINT_BOUNDED_ABOVE: LADSPA_PortRangeHintDescriptor = 0x2;
const LADSPA_HINT_TOGGLED: LADSPA_PortRangeHintDescriptor = 0x4;
const LADSPA_HINT_DEFAULT_0: LADSPA_PortRangeHintDescriptor = 0x200;
const LADSPA_HINT_DEFAULT_1: LADSPA_PortRangeHintDescriptor = 0x240;
const LADSPA_HINT_DEFAULT_LOW: LADSPA_PortRangeHintDescriptor = 0x140;
const LADSPA_HINT_DEFAULT_MIDDLE: LADSPA_PortRangeHintDescriptor = 0x180;

#[repr(C)]
pub struct LADSPA_PortRangeHint {
    hint_descriptor: LADSPA_PortRangeHintDescriptor,
    lower_bound: LADSPA_Data,
    upper_bound: LADSPA_Data,
}

#[repr(C)]
pub struct LADSPA_Descriptor {
    unique_id: libc::c_ulong,
    label: *const c_char,
    properties: LADSPA_Properties,
    name: *const c_char,
    maker: *const c_char,
    copyright: *const c_char,
    port_count: libc::c_ulong,
    port_descriptors: *const LADSPA_PortDescriptor,
    port_names: *const *const c_char,
    port_range_hints: *const LADSPA_PortRangeHint,
    implementation_data: *mut c_void,

    instantiate: Option<
        extern "C" fn(
            descriptor: *const LADSPA_Descriptor,
            sample_rate: libc::c_ulong,
        ) -> LADSPA_Handle,
    >,
    connect_port: Option<
        extern "C" fn(
            instance: LADSPA_Handle,
            port: libc::c_ulong,
            data_location: *mut LADSPA_Data,
        ),
    >,
    activate: Option<extern "C" fn(instance: LADSPA_Handle)>,
    run: Option<extern "C" fn(instance: LADSPA_Handle, sample_count: libc::c_ulong)>,
    run_adding: Option<extern "C" fn(instance: LADSPA_Handle, sample_count: libc::c_ulong)>,
    set_run_adding_gain: Option<extern "C" fn(instance: LADSPA_Handle, gain: LADSPA_Data)>,
    deactivate: Option<extern "C" fn(instance: LADSPA_Handle)>,
    cleanup: Option<extern "C" fn(instance: LADSPA_Handle)>,
}

unsafe impl Send for LADSPA_Descriptor {}
unsafe impl Sync for LADSPA_Descriptor {}

type LADSPA_Handle = *mut c_void;

// ============================================================================
// Channel State Structure
// Holds state lines, delay lines, and algorithms for one audio channel.
// ============================================================================
struct ChannelState {
    input_fifo: Vec<f32>,
    output_accum: Vec<f32>,
    fifo_fill: usize,
    noise_profile: Vec<f32>,
    profile_loaded: bool,
    prev_magnitude: Vec<f32>,
    prev_clean_mag: Vec<f32>,
    transient_hold: usize,
    flux_mean: f32,
    delay_line: Vec<f32>,
    delay_ptr: usize,
    lookahead_delay: Vec<f32>,
    lookahead_ptr: usize,
    wlp: WlpDetector,
    mcra: McraState,
    fft_in: Vec<Complex32>,
    mag: Vec<f32>,
    pub repaired: Vec<bool>,
}

impl ChannelState {
    fn new(sample_rate: u32, lookahead_samples: usize) -> Self {
        Self {
            input_fifo: vec![0.0; FFT_SIZE * 2],
            output_accum: vec![0.0; FFT_SIZE * 2],
            fifo_fill: 0,
            noise_profile: vec![0.0; BINS],
            profile_loaded: false,
            prev_magnitude: vec![0.0; BINS],
            prev_clean_mag: vec![0.0; BINS],
            transient_hold: 0,
            flux_mean: 0.01,
            delay_line: vec![0.0; HOP_SIZE + lookahead_samples],
            delay_ptr: 0,
            lookahead_delay: vec![0.0; lookahead_samples],
            lookahead_ptr: 0,
            wlp: WlpDetector::new(sample_rate),
            mcra: McraState::new(),
            fft_in: vec![Complex32::new(0.0, 0.0); FFT_SIZE],
            mag: vec![0.0; BINS],
            repaired: vec![false; HOP_SIZE],
        }
    }
}

struct WriteThreadState {
    write_buffer: Vec<f32>,
    write_pending: bool,
    thread_should_exit: bool,
}

/// Shared atomics for lock-free communication between the audio thread and
/// the background writer thread. Avoids any blocking operations on the audio path.
struct SharedAtomics {
    cii: AtomicU32,
    mcra_active: AtomicBool,
    learning: AtomicBool,
    /// Log event flags — audio thread sets these; writer thread prints and clears.
    /// 0 = no event, 1 = auto-cal armed, 2 = auto-cal triggered,
    /// 3 = learning started, 4 = learning cancelled, 5 = learning completed,
    /// 6 = fingerprint write deferred (lock contention)
    log_event: AtomicU8,
    thread_should_exit: AtomicBool,
}

// ============================================================================
// Fixed-Capacity Sample Ring Buffer (real-time safe, no allocations)
// ============================================================================
struct SampleBuffer {
    data: Vec<f32>,
    read: usize,
    write: usize,
    count: usize,
}

impl SampleBuffer {
    fn new(capacity: usize) -> Self {
        Self {
            data: vec![0.0; capacity],
            read: 0,
            write: 0,
            count: 0,
        }
    }

    #[inline]
    fn len(&self) -> usize {
        self.count
    }

    #[inline]
    fn push(&mut self, val: f32) {
        self.data[self.write] = val;
        self.write = (self.write + 1) % self.data.len();
        if self.count < self.data.len() {
            self.count += 1;
        } else {
            // Overwriting oldest sample — advance read pointer
            self.read = (self.read + 1) % self.data.len();
        }
    }

    #[inline]
    fn pop(&mut self) -> Option<f32> {
        if self.count == 0 {
            return None;
        }
        let val = self.data[self.read];
        self.read = (self.read + 1) % self.data.len();
        self.count -= 1;
        Some(val)
    }
}

// ============================================================================
// Main LADSPA Plugin Instance State
// Handles stereo channels, auto-calibration, and background thread logic.
// ============================================================================
struct SvnrPlugin {
    sample_rate: u32,
    lookahead_samples: usize,
    learn_frames: usize,
    left: ChannelState,
    right: ChannelState,

    // Host connected buffers
    port_input_l: *const f32,
    port_input_r: *const f32,
    port_output_l: *mut f32,
    port_output_r: *mut f32,
    port_bypass: *const f32,
    port_learn: *mut f32,
    port_strength: *const f32,
    port_floor: *const f32,
    port_click: *const f32,
    port_crackle: *const f32,
    port_gain: *const f32,
    port_adapt: *const f32,

    window: Vec<f32>,
    learn_accum_l: Vec<f32>,
    learn_accum_r: Vec<f32>,
    learn_frame_count: usize,
    is_learning: bool,

    write_prod: Option<rtrb::Producer<f32>>,
    shared: Arc<SharedAtomics>,
    write_thread_handle: Option<thread::JoinHandle<()>>,

    auto_ready: bool,
    silence_timer: f32,
    signal_timer: f32,
    settle_timer: f32,

    floor_min_a: f32,
    floor_min_b: f32,
    floor_timer: f32,
    env_rms: f32,

    fft_forward: Arc<dyn rustfft::Fft<f32>>,
    fft_inverse: Arc<dyn rustfft::Fft<f32>>,

    status_write_counter: usize,

    // Ring buffers to decouple host callback size from HOP_SIZE
    in_buf_l: SampleBuffer,
    in_buf_r: SampleBuffer,
    out_buf_l: SampleBuffer,
    out_buf_r: SampleBuffer,
}

static DESCRIPTOR: OnceLock<LADSPA_Descriptor> = OnceLock::new();

static PORT_DESCRIPTORS: [LADSPA_PortDescriptor; 12] = [
    LADSPA_PORT_INPUT | LADSPA_PORT_AUDIO,   // L_IN
    LADSPA_PORT_INPUT | LADSPA_PORT_AUDIO,   // R_IN
    LADSPA_PORT_OUTPUT | LADSPA_PORT_AUDIO,  // L_OUT
    LADSPA_PORT_OUTPUT | LADSPA_PORT_AUDIO,  // R_OUT
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // BYPASS
    LADSPA_PORT_INPUT | LADSPA_PORT_OUTPUT | LADSPA_PORT_CONTROL, // LEARN
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // STRENGTH
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // FLOOR
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // CLICK
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // CRACKLE
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // GAIN
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // ADAPT
];

struct PortNamesWrapper([*const c_char; 12]);
unsafe impl Sync for PortNamesWrapper {}

static PORT_NAMES: PortNamesWrapper = PortNamesWrapper([
    c"Input Left".as_ptr(),
    c"Input Right".as_ptr(),
    c"Output Left".as_ptr(),
    c"Output Right".as_ptr(),
    c"Bypass".as_ptr(),
    c"Learn".as_ptr(),
    c"Strength".as_ptr(),
    c"Floor".as_ptr(),
    c"Click Sensitivity".as_ptr(),
    c"Crackle Suppression".as_ptr(),
    c"Output Gain".as_ptr(),
    c"Noise Adapt Rate".as_ptr(),
]);

static PORT_RANGE_HINTS: [LADSPA_PortRangeHint; 12] = [
    LADSPA_PortRangeHint {
        hint_descriptor: 0,
        lower_bound: 0.0,
        upper_bound: 0.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: 0,
        lower_bound: 0.0,
        upper_bound: 0.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: 0,
        lower_bound: 0.0,
        upper_bound: 0.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: 0,
        lower_bound: 0.0,
        upper_bound: 0.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: LADSPA_HINT_TOGGLED | LADSPA_HINT_DEFAULT_0,
        lower_bound: 0.0,
        upper_bound: 0.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: LADSPA_HINT_TOGGLED | LADSPA_HINT_DEFAULT_0,
        lower_bound: 0.0,
        upper_bound: 0.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW
            | LADSPA_HINT_BOUNDED_ABOVE
            | LADSPA_HINT_DEFAULT_1,
        lower_bound: 0.0,
        upper_bound: 10.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW
            | LADSPA_HINT_BOUNDED_ABOVE
            | LADSPA_HINT_DEFAULT_LOW,
        lower_bound: 0.001,
        upper_bound: 0.50,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW
            | LADSPA_HINT_BOUNDED_ABOVE
            | LADSPA_HINT_DEFAULT_MIDDLE,
        lower_bound: 0.0,
        upper_bound: 1.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW
            | LADSPA_HINT_BOUNDED_ABOVE
            | LADSPA_HINT_DEFAULT_MIDDLE,
        lower_bound: 0.0,
        upper_bound: 1.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW
            | LADSPA_HINT_BOUNDED_ABOVE
            | LADSPA_HINT_DEFAULT_0,
        lower_bound: -6.0,
        upper_bound: 6.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW
            | LADSPA_HINT_BOUNDED_ABOVE
            | LADSPA_HINT_DEFAULT_MIDDLE,
        lower_bound: 0.0,
        upper_bound: 1.0,
    },
];

pub extern "C" fn instantiate_svnr(
    _descriptor: *const LADSPA_Descriptor,
    sample_rate: libc::c_ulong,
) -> LADSPA_Handle {
    let lookahead_samples = (0.003 * sample_rate as f32).round() as usize;
    let learn_frames = (3.0 * sample_rate as f32 / HOP_SIZE as f32).round() as usize;

    let mut left = ChannelState::new(sample_rate as u32, lookahead_samples);
    let mut right = ChannelState::new(sample_rate as u32, lookahead_samples);

    // Sine Window setup (satisfies constant-overlap-add constraint perfectly)
    // Reuses a single static allocation — computed once, cloned per instance.
    let window = WINDOW
        .get_or_init(|| {
            let mut w = vec![0.0; FFT_SIZE];
            for i in 0..FFT_SIZE {
                let val = 0.5
                    * (1.0 - ((2.0 * std::f32::consts::PI * i as f32) / (FFT_SIZE as f32)).cos());
                w[i] = val.sqrt();
            }
            w
        })
        .clone();

    // Attempt to restore noise fingerprint baseline from XDG config directory
    if let Ok(mut f) = File::open(get_fingerprint_path()) {
        if let Ok(metadata) = f.metadata() {
            let len = metadata.len();
            if len == (BINS * 2 * 4 + 4) as u64 || len == (BINS * 2 * 4) as u64 {
                let is_v2 = len == (BINS * 2 * 4 + 4) as u64;
                let mut valid = true;

                if is_v2 {
                    let mut version_bytes = [0u8; 4];
                    if f.read_exact(&mut version_bytes).is_ok() {
                        let version = u32::from_le_bytes(version_bytes);
                        if version != FINGERPRINT_VERSION {
                            valid = false;
                        }
                    } else {
                        valid = false;
                    }
                }

                if valid {
                    let mut temp = vec![0.0; BINS * 2];
                    let bytes: &mut [u8] = unsafe {
                        slice::from_raw_parts_mut(temp.as_mut_ptr() as *mut u8, temp.len() * 4)
                    };
                    if f.read_exact(bytes).is_ok() {
                        for i in 0..BINS {
                            let mut l: f32 = temp[i];
                            let mut r: f32 = temp[BINS + i];
                            if l.is_nan() || l.is_infinite() {
                                l = 0.0;
                            }
                            if r.is_nan() || r.is_infinite() {
                                r = 0.0;
                            }
                            left.noise_profile[i] = l;
                            right.noise_profile[i] = r;
                        }
                        left.profile_loaded = true;
                        right.profile_loaded = true;
                        left.mcra.seed_from_profile(&left.noise_profile);
                        right.mcra.seed_from_profile(&right.noise_profile);
                        println!("[SVNR] Restored saved noise fingerprint successfully.");
                    }
                } else {
                    println!("[SVNR] Invalid fingerprint version. Ignoring.");
                }
            } else {
                println!("[SVNR] Saved fingerprint size mismatch. Ignoring.");
            }
        }
    }

    // Threading for writing fingerprint files asynchronously to avoid blockages
    let shared = Arc::new(SharedAtomics {
        cii: AtomicU32::new(0),
        mcra_active: AtomicBool::new(false),
        learning: AtomicBool::new(false),
        log_event: AtomicU8::new(0),
        thread_should_exit: AtomicBool::new(false),
    });

    let (write_prod, mut write_cons) = rtrb::RingBuffer::<f32>::new(BINS * 2);

    let shared_clone = Arc::clone(&shared);
    let write_thread_handle = thread::spawn(move || {
        let mut last_status_write = Instant::now();
        let mut temp_buffer = vec![0.0; BINS * 2];
        loop {
            thread::sleep(Duration::from_millis(50));
            if shared_clone.thread_should_exit.load(Ordering::Acquire) {
                break;
            }

            if let Ok(chunk) = write_cons.read_chunk(BINS * 2) {
                let (first, second) = chunk.as_slices();
                let len1 = first.len();
                temp_buffer[..len1].copy_from_slice(first);
                if len1 < BINS * 2 {
                    temp_buffer[len1..].copy_from_slice(second);
                }
                chunk.commit(BINS * 2);

                // Save fingerprint
                let f_path = get_fingerprint_path();
                if let Ok(mut f) = File::create(&f_path) {
                    let _ = f.write_all(&FINGERPRINT_VERSION.to_le_bytes());
                    let bytes: &[u8] = unsafe {
                        slice::from_raw_parts(
                            temp_buffer.as_ptr() as *const u8,
                            temp_buffer.len() * 4,
                        )
                    };
                    if f.write_all(bytes).is_ok() {
                        println!("[SVNR] Successfully wrote fingerprint to {}", f_path);
                    } else {
                        eprintln!("[SVNR] Error: Failed to write fingerprint.");
                    }
                }
            }

            let now = Instant::now();
            if now.duration_since(last_status_write) >= Duration::from_secs(1) {
                last_status_write = now;
                let cii = shared_clone.cii.load(Ordering::Acquire);
                let mcra_active = shared_clone.mcra_active.load(Ordering::Acquire);
                let is_learning = shared_clone.learning.load(Ordering::Acquire);

                let json = format!(
                    "{{\"cii\":{},\"mcra_active\":{},\"is_learning\":{}}}\n",
                    cii, mcra_active, is_learning
                );
                let status_path = get_status_path();
                let tmp_path = format!("{}.tmp", status_path);
                if let Ok(mut f) = File::create(&tmp_path) {
                    let _ = f.write_all(json.as_bytes());
                    let _ = std::fs::rename(&tmp_path, &status_path);
                }
            }

            // Handle deferred log events from the audio thread
            let event = shared_clone.log_event.swap(0, Ordering::Acquire);
            match event {
                1 => println!("[SVNR] Auto-calibration armed (silence detected)."),
                2 => println!("[SVNR] Auto-calibration triggered: learning noise floor."),
                3 => println!("[SVNR] Noise learning active..."),
                4 => println!("[SVNR] Noise learning cancelled."),
                5 => println!("[SVNR] Fingerprint learning completed. Saved to disk."),
                6 => eprintln!(
                    "[SVNR] Warning: fingerprint write deferred (writer lock contention)."
                ),
                _ => {}
            }
        }
    });

    let mut planner = FftPlanner::new();
    let fft_forward = planner.plan_fft_forward(FFT_SIZE);
    let fft_inverse = planner.plan_fft_inverse(FFT_SIZE);

    let plugin = Box::new(SvnrPlugin {
        sample_rate: sample_rate as u32,
        lookahead_samples,
        learn_frames,
        left,
        right,
        port_input_l: std::ptr::null(),
        port_input_r: std::ptr::null(),
        port_output_l: std::ptr::null_mut(),
        port_output_r: std::ptr::null_mut(),
        port_bypass: std::ptr::null(),
        port_learn: std::ptr::null_mut(),
        port_strength: std::ptr::null(),
        port_floor: std::ptr::null(),
        port_click: std::ptr::null(),
        port_crackle: std::ptr::null(),
        port_gain: std::ptr::null(),
        port_adapt: std::ptr::null(),
        window,
        learn_accum_l: vec![0.0; BINS],
        learn_accum_r: vec![0.0; BINS],
        learn_frame_count: 0,
        is_learning: false,
        write_prod: Some(write_prod),
        shared,
        write_thread_handle: Some(write_thread_handle),
        auto_ready: false,
        silence_timer: 0.0,
        signal_timer: 0.0,
        settle_timer: 0.0,
        floor_min_a: 1.0,
        floor_min_b: 1.0,
        floor_timer: 0.0,
        env_rms: 0.0,
        fft_forward,
        fft_inverse,
        status_write_counter: 0,
        in_buf_l: SampleBuffer::new(FFT_SIZE * 2),
        in_buf_r: SampleBuffer::new(FFT_SIZE * 2),
        out_buf_l: SampleBuffer::new(FFT_SIZE * 2),
        out_buf_r: SampleBuffer::new(FFT_SIZE * 2),
    });

    Box::into_raw(plugin) as LADSPA_Handle
}

pub extern "C" fn connect_port_svnr(
    instance: LADSPA_Handle,
    port: libc::c_ulong,
    data_location: *mut LADSPA_Data,
) {
    let plugin = unsafe { &mut *(instance as *mut SvnrPlugin) };
    match port as usize {
        SVNR_INPUT_L => plugin.port_input_l = data_location as *const f32,
        SVNR_INPUT_R => plugin.port_input_r = data_location as *const f32,
        SVNR_OUTPUT_L => plugin.port_output_l = data_location,
        SVNR_OUTPUT_R => plugin.port_output_r = data_location,
        SVNR_BYPASS => plugin.port_bypass = data_location as *const f32,
        SVNR_LEARN => plugin.port_learn = data_location,
        SVNR_STRENGTH => plugin.port_strength = data_location as *const f32,
        SVNR_FLOOR => plugin.port_floor = data_location as *const f32,
        SVNR_CLICK => plugin.port_click = data_location as *const f32,
        SVNR_CRACKLE => plugin.port_crackle = data_location as *const f32,
        SVNR_GAIN => plugin.port_gain = data_location as *const f32,
        SVNR_ADAPT => plugin.port_adapt = data_location as *const f32,
        _ => {}
    }
}

// ============================================================================
// Stereo Processing Execution Block
// Implements overlap-add FFT block analysis, dynamic spectral subtraction,
// and synthesis reconstruction.
// ============================================================================
fn process_stereo(
    plugin: &mut SvnrPlugin,
    fft_forward: &dyn rustfft::Fft<f32>,
    fft_inverse: &dyn rustfft::Fft<f32>,
    input_block_l: &mut [f32; HOP_SIZE],
    input_block_r: &mut [f32; HOP_SIZE],
    output_block_l: &mut [f32; HOP_SIZE],
    output_block_r: &mut [f32; HOP_SIZE],
    strength: f32,
    floor_val: f32,
    click_sense: f32,
    crackle_sense: f32,
    gate_factor: f32,
) {
    apply_wlp_repair(
        input_block_l,
        &mut plugin.left.repaired,
        click_sense,
        crackle_sense,
    );
    apply_wlp_repair(
        input_block_r,
        &mut plugin.right.repaired,
        click_sense,
        crackle_sense,
    );

    // Stage input into FIFOs
    for i in 0..HOP_SIZE {
        plugin.left.input_fifo[plugin.left.fifo_fill + i] = input_block_l[i];
        plugin.right.input_fifo[plugin.right.fifo_fill + i] = input_block_r[i];
    }
    plugin.left.fifo_fill += HOP_SIZE;
    plugin.right.fifo_fill += HOP_SIZE;

    if plugin.left.fifo_fill >= FFT_SIZE {
        // 1. Forward FFT with synthesis windowing
        for i in 0..FFT_SIZE {
            plugin.left.fft_in[i] =
                Complex32::new(plugin.left.input_fifo[i] * plugin.window[i], 0.0);
            plugin.right.fft_in[i] =
                Complex32::new(plugin.right.input_fifo[i] * plugin.window[i], 0.0);
        }

        fft_forward.process(&mut plugin.left.fft_in);
        fft_forward.process(&mut plugin.right.fft_in);

        // 2. Magnitude extraction
        for i in 0..BINS {
            plugin.left.mag[i] = plugin.left.fft_in[i].norm();
            plugin.right.mag[i] = plugin.right.fft_in[i].norm();
        }

        // 3. Spectral Flux: measures frame-to-frame positive magnitude changes.
        // Used to detect quick onsets and musical transients, reducing suppression
        // strength to avoid transient smearing.
        let mut flux_l = 0.0;
        let mut flux_r = 0.0;
        for i in 0..BINS {
            let diff_l = plugin.left.mag[i] - plugin.left.prev_magnitude[i];
            if diff_l > 0.0 {
                flux_l += diff_l;
            }
            plugin.left.prev_magnitude[i] = plugin.left.mag[i];

            let diff_r = plugin.right.mag[i] - plugin.right.prev_magnitude[i];
            if diff_r > 0.0 {
                flux_r += diff_r;
            }
            plugin.right.prev_magnitude[i] = plugin.right.mag[i];
        }

        plugin.left.flux_mean = 0.95 * plugin.left.flux_mean + 0.05 * flux_l;
        plugin.right.flux_mean = 0.95 * plugin.right.flux_mean + 0.05 * flux_r;

        let is_transient_l = flux_l > 2.0 * plugin.left.flux_mean && flux_l > 0.01;
        if is_transient_l && plugin.left.transient_hold == 0 {
            plugin.left.transient_hold = 2; // hold attenuation drop for 2 blocks (~21ms)
        }

        let is_transient_r = flux_r > 2.0 * plugin.right.flux_mean && flux_r > 0.01;
        if is_transient_r && plugin.right.transient_hold == 0 {
            plugin.right.transient_hold = 2;
        }

        // 4. Update the MCRA dynamic tracker
        plugin.left.mcra.update(&plugin.left.mag);
        plugin.right.mcra.update(&plugin.right.mag);

        // 5. Apply Gain Adjustments
        for i in 0..BINS {
            let l_real = plugin.left.fft_in[i].re;
            let l_imag = plugin.left.fft_in[i].im;
            let r_real = plugin.right.fft_in[i].re;
            let r_imag = plugin.right.fft_in[i].im;

            let l_mag = plugin.left.mag[i];
            let r_mag = plugin.right.mag[i];

            // Coherence estimation: lowers subtraction strength for correlated
            // stereo signals (monophonic center vocals) to maintain center image stability.
            let dot_product = l_real * r_real + l_imag * r_imag;
            let correlation = if l_mag * r_mag > 1e-10 {
                dot_product / (l_mag * r_mag)
            } else {
                0.0
            };
            let corr_factor = if correlation > 0.8 { 0.5 } else { 1.0 };

            let mut strength_l = strength * corr_factor;
            if plugin.left.transient_hold > 0 {
                strength_l *= 0.0; // H13: kill MMSE on transient frames to prevent onset smearing
            }
            let mut strength_r = strength * corr_factor;
            if plugin.right.transient_hold > 0 {
                strength_r *= 0.0;
            }

            // Frequency Weighting (Treble protection shelf & Sub-bass protection):
            // 2kHz - 8kHz: Primary crackle & click frequency band -> full target subtraction.
            // 8kHz - 12kHz: Upper treble sibilance/hiss -> 0.6x subtraction to prevent muffling.
            // >12kHz: Air band -> 0.15x subtraction to protect extreme highs and retain brightness.
            // <200Hz: Bass band -> 0.3x subtraction to safeguard sub-bass frequencies.
            let freq_hz = (i as f32) * (plugin.sample_rate as f32) / (FFT_SIZE as f32);
            let base_weight = if freq_hz > 2000.0 && freq_hz < 8000.0 {
                1.5
            } else if freq_hz >= 8000.0 && freq_hz < 12000.0 {
                0.6
            } else if freq_hz >= 12000.0 {
                0.15
            } else if freq_hz <= 200.0 {
                0.3
            } else {
                1.0
            };

            // Dynamic Silence Gating: when music stops (gate_factor -> 1.0),
            // protection weights interpolate to 1.0 to fully mute residual hiss.
            let freq_weight = base_weight * (1.0 - gate_factor) + (1.0 * gate_factor);

            // Teager-Kaiser Energy scaling:
            // Scales high-frequency target based on real-time Crackle Intensity Index.
            // When crackles are actively detected, subtraction strength is dynamically boosted.
            // H4 (CII dampening): WlpDetector's kurtosis gate already suppresses
            // non-impulsive errors, producing lower CII on musical attacks than
            // TKEO did. On spectral-flux transient blocks, only 20% of CII
            // passes through as a safety net — prevents treble dulling.
            let cii_l = plugin.left.wlp.cii;
            let cii_r = plugin.right.wlp.cii;
            let trans_l = is_transient_l || plugin.left.transient_hold > 0;
            let trans_r = is_transient_r || plugin.right.transient_hold > 0;
            let eff_cii_l = if trans_l { cii_l * 0.2 } else { cii_l };
            let eff_cii_r = if trans_r { cii_r * 0.2 } else { cii_r };
            let high_freq_boost_l = 1.5 + eff_cii_l * 1.0;
            let high_freq_boost_r = 1.5 + eff_cii_r * 1.0;

            let band_weight_l = if freq_hz < 500.0 {
                0.2
            } else if freq_hz < 4000.0 {
                0.7
            } else {
                high_freq_boost_l
            };
            let band_weight_r = if freq_hz < 500.0 {
                0.2
            } else if freq_hz < 4000.0 {
                0.7
            } else {
                high_freq_boost_r
            };

            let alpha_l = (strength_l * 0.25 * band_weight_l * freq_weight)
                .max(0.0)
                .min(1.0);
            let alpha_r = (strength_r * 0.25 * band_weight_r * freq_weight)
                .max(0.0)
                .min(1.0);

            let mut out_l_re = l_real;
            let mut out_l_im = l_imag;
            let mut out_r_re = r_real;
            let mut out_r_im = r_imag;

            if plugin.is_learning {
                plugin.learn_accum_l[i] += l_mag;
                plugin.learn_accum_r[i] += r_mag;
            } else {
                // --- LEFT CHANNEL ---
                let noise_val_l = if plugin.left.mcra.initialized {
                    plugin.left.mcra.noise_magnitude(i)
                } else if plugin.left.profile_loaded {
                    plugin.left.noise_profile[i]
                } else {
                    0.0
                };

                (out_l_re, out_l_im) = apply_bin_gain(
                    l_mag,
                    l_real,
                    l_imag,
                    noise_val_l,
                    &mut plugin.left.prev_clean_mag[i],
                    alpha_l,
                    floor_val,
                );

                // --- RIGHT CHANNEL ---
                let noise_val_r = if plugin.right.mcra.initialized {
                    plugin.right.mcra.noise_magnitude(i)
                } else if plugin.right.profile_loaded {
                    plugin.right.noise_profile[i]
                } else {
                    0.0
                };

                (out_r_re, out_r_im) = apply_bin_gain(
                    r_mag,
                    r_real,
                    r_imag,
                    noise_val_r,
                    &mut plugin.right.prev_clean_mag[i],
                    alpha_r,
                    floor_val,
                );
            }

            plugin.left.fft_in[i] = Complex32::new(out_l_re, out_l_im);
            plugin.right.fft_in[i] = Complex32::new(out_r_re, out_r_im);
        }

        if plugin.left.transient_hold > 0 {
            plugin.left.transient_hold -= 1;
        }
        if plugin.right.transient_hold > 0 {
            plugin.right.transient_hold -= 1;
        }

        // Conjugate symmetry reconstruction for IFFT
        let half_fft = FFT_SIZE / 2;

        // Enforce real-valued DC and Nyquist bins (prevent IFFT reconstruction artifacts)
        plugin.left.fft_in[0].im = 0.0;
        plugin.left.fft_in[half_fft].im = 0.0;
        plugin.right.fft_in[0].im = 0.0;
        plugin.right.fft_in[half_fft].im = 0.0;

        for i in 1..half_fft {
            plugin.left.fft_in[FFT_SIZE - i] = plugin.left.fft_in[i].conj();
            plugin.right.fft_in[FFT_SIZE - i] = plugin.right.fft_in[i].conj();
        }

        // Backward IFFT
        fft_inverse.process(&mut plugin.left.fft_in);
        fft_inverse.process(&mut plugin.right.fft_in);

        // Hanning synthesis window + overlap-add
        // COLA normalization: sqrt-Hann analysis × sqrt-Hann synthesis = Hann.
        // Hann COLA sum with 50% overlap ≈ 1.0, so only IFFT normalization (1/N) is needed.
        let scale = 1.0 / (FFT_SIZE as f32);
        for i in 0..FFT_SIZE {
            let ws = plugin.window[i] * scale;
            plugin.left.output_accum[i] += plugin.left.fft_in[i].re * ws;
            plugin.right.output_accum[i] += plugin.right.fft_in[i].re * ws;
        }

        // Shift FIFOs by HOP_SIZE
        plugin
            .left
            .input_fifo
            .copy_within(HOP_SIZE..FFT_SIZE * 2, 0);
        plugin
            .right
            .input_fifo
            .copy_within(HOP_SIZE..FFT_SIZE * 2, 0);
        plugin.left.fifo_fill -= HOP_SIZE;
        plugin.right.fifo_fill -= HOP_SIZE;
    }

    // Write processed block
    for i in 0..HOP_SIZE {
        output_block_l[i] = plugin.left.output_accum[i];
        output_block_r[i] = plugin.right.output_accum[i];
    }

    // Shift accumulation buffers
    plugin
        .left
        .output_accum
        .copy_within(HOP_SIZE..FFT_SIZE * 2, 0);
    plugin.left.output_accum[HOP_SIZE..FFT_SIZE * 2].fill(0.0);
    plugin
        .right
        .output_accum
        .copy_within(HOP_SIZE..FFT_SIZE * 2, 0);
    plugin.right.output_accum[HOP_SIZE..FFT_SIZE * 2].fill(0.0);
}

// ============================================================================
// LADSPA Process Cycle Entry Point
// ============================================================================
pub extern "C" fn run_svnr(instance: LADSPA_Handle, sample_count: libc::c_ulong) {
    let plugin = unsafe { &mut *(instance as *mut SvnrPlugin) };

    // Safety: LADSPA spec requires all ports connected before run().
    // These assertions catch host bugs in debug builds at zero release cost.
    debug_assert!(
        !plugin.port_input_l.is_null(),
        "SVNR: port_input_l not connected"
    );
    debug_assert!(
        !plugin.port_input_r.is_null(),
        "SVNR: port_input_r not connected"
    );
    debug_assert!(
        !plugin.port_output_l.is_null(),
        "SVNR: port_output_l not connected"
    );
    debug_assert!(
        !plugin.port_output_r.is_null(),
        "SVNR: port_output_r not connected"
    );
    debug_assert!(
        !plugin.port_bypass.is_null(),
        "SVNR: port_bypass not connected"
    );
    debug_assert!(
        !plugin.port_learn.is_null(),
        "SVNR: port_learn not connected"
    );
    debug_assert!(
        !plugin.port_strength.is_null(),
        "SVNR: port_strength not connected"
    );
    debug_assert!(
        !plugin.port_floor.is_null(),
        "SVNR: port_floor not connected"
    );

    let bypass = unsafe { *plugin.port_bypass >= 0.5 };

    if bypass {
        plugin.auto_ready = false;
        plugin.silence_timer = 0.0;
        plugin.signal_timer = 0.0;
        plugin.settle_timer = 0.0;
    }

    // Calculate RMS of incoming block to drive auto-calibration trigger
    let mut rms_sum = 0.0;
    let sample_count_usize = sample_count as usize;
    if sample_count_usize > 0 {
        let in_l = unsafe { slice::from_raw_parts(plugin.port_input_l, sample_count_usize) };
        let in_r = unsafe { slice::from_raw_parts(plugin.port_input_r, sample_count_usize) };
        for i in 0..sample_count_usize {
            let mut l = in_l[i];
            let mut r = in_r[i];
            if l.is_nan() || l.is_infinite() {
                l = 0.0;
            }
            if r.is_nan() || r.is_infinite() {
                r = 0.0;
            }
            rms_sum += (l * l + r * r) as f64;
        }
    }
    let block_rms = ((rms_sum
        / (2.0
            * (if sample_count_usize > 0 {
                sample_count_usize
            } else {
                1
            }) as f64)) as f32)
        .sqrt();

    // Fast attack, slow release RMS envelope (approx 100ms release)
    if block_rms > plugin.env_rms {
        plugin.env_rms = block_rms;
    } else {
        plugin.env_rms = plugin.env_rms * 0.95 + block_rms * 0.05;
    }
    let env_rms = plugin.env_rms;

    // Auto-calibration state machine:
    // 1. Detects continuous silence for 10s (lead-in setup).
    // 2. Arms auto-calibration.
    // 3. When needle lands (signal RMS jumps), waits 0.6s for landing thump to settle.
    // 4. Triggers *port_learn = 1.0 (noise profiling).
    let block_duration = (sample_count as f32) / (plugin.sample_rate as f32);
    let silence_threshold = 0.0015;
    let signal_threshold = 0.003;

    if block_rms < silence_threshold {
        plugin.silence_timer += block_duration;
        plugin.signal_timer = 0.0;
        plugin.settle_timer = 0.0;
        if plugin.silence_timer >= 10.0 {
            if !plugin.auto_ready {
                plugin.shared.log_event.store(1, Ordering::Release);
                plugin.auto_ready = true;
            }
        }
    } else {
        plugin.silence_timer = 0.0;
        if plugin.auto_ready {
            if block_rms >= signal_threshold {
                plugin.signal_timer += block_duration;
                if plugin.signal_timer >= 0.1 {
                    plugin.settle_timer += block_duration;
                    if plugin.settle_timer >= 0.6 {
                        plugin.auto_ready = false;
                        plugin.signal_timer = 0.0;
                        plugin.settle_timer = 0.0;
                        unsafe {
                            *plugin.port_learn = 1.0;
                        }
                        plugin.shared.log_event.store(2, Ordering::Release);
                    }
                }
            } else {
                plugin.signal_timer = 0.0;
                plugin.settle_timer = 0.0;
            }
        }
    }

    let learn_signal = unsafe { *plugin.port_learn >= 0.5 };
    let mut strength = unsafe { *plugin.port_strength };
    let mut floor_val = unsafe { *plugin.port_floor };

    // 5-second minimum RMS tracking for adaptive noise floor
    plugin.floor_timer += block_duration;
    if env_rms > 0.0001 {
        // ignore perfect silence (ADC off)
        if env_rms < plugin.floor_min_b {
            plugin.floor_min_b = env_rms;
        }
    }
    if plugin.floor_timer >= 2.5 {
        plugin.floor_min_a = plugin.floor_min_b;
        plugin.floor_min_b = env_rms.max(0.0001);
        plugin.floor_timer = 0.0;
    }

    let adapt_sense = unsafe { *plugin.port_adapt };
    if adapt_sense > 0.0 {
        let tracked_min = plugin.floor_min_a.min(plugin.floor_min_b);
        floor_val = floor_val * (1.0 - adapt_sense) + tracked_min * adapt_sense;
    }

    if strength < 0.0 {
        strength = 0.0;
    }
    if strength > 10.0 {
        strength = 10.0;
    }
    if floor_val < 0.001 {
        floor_val = 0.001;
    }
    if floor_val > 0.5 {
        floor_val = 0.5;
    }

    if learn_signal && !plugin.is_learning {
        plugin.learn_accum_l.fill(0.0);
        plugin.learn_accum_r.fill(0.0);
        plugin.learn_frame_count = 0;
        plugin.shared.log_event.store(3, Ordering::Release);
        plugin.is_learning = true;
    } else if !learn_signal && plugin.is_learning {
        plugin.shared.log_event.store(4, Ordering::Release);
        plugin.is_learning = false;
    }

    if sample_count_usize == 0 {
        return;
    }

    let in_l = unsafe { slice::from_raw_parts(plugin.port_input_l, sample_count_usize) };
    let in_r = unsafe { slice::from_raw_parts(plugin.port_input_r, sample_count_usize) };
    let out_l = unsafe { slice::from_raw_parts_mut(plugin.port_output_l, sample_count_usize) };
    let out_r = unsafe { slice::from_raw_parts_mut(plugin.port_output_r, sample_count_usize) };

    if bypass {
        for i in 0..sample_count_usize {
            let mut val_l = in_l[i];
            let mut val_r = in_r[i];
            if val_l.is_nan() || val_l.is_infinite() {
                val_l = 0.0;
            }
            if val_r.is_nan() || val_r.is_infinite() {
                val_r = 0.0;
            }
            out_l[i] = plugin.left.delay_line[plugin.left.delay_ptr];
            out_r[i] = plugin.right.delay_line[plugin.right.delay_ptr];
            plugin.left.delay_line[plugin.left.delay_ptr] = val_l;
            plugin.right.delay_line[plugin.right.delay_ptr] = val_r;
            plugin.left.delay_ptr =
                (plugin.left.delay_ptr + 1) % (HOP_SIZE + plugin.lookahead_samples);
            plugin.right.delay_ptr =
                (plugin.right.delay_ptr + 1) % (HOP_SIZE + plugin.lookahead_samples);

            plugin.left.lookahead_delay[plugin.left.lookahead_ptr] = val_l;
            plugin.right.lookahead_delay[plugin.right.lookahead_ptr] = val_r;
            plugin.left.lookahead_ptr = (plugin.left.lookahead_ptr + 1) % plugin.lookahead_samples;
            plugin.right.lookahead_ptr =
                (plugin.right.lookahead_ptr + 1) % plugin.lookahead_samples;

            let _ = plugin.left.wlp.process(val_l);
            let _ = plugin.right.wlp.process(val_r);
        }
    } else {
        // Emit as many processed samples as the host requested
        // We MUST pop from out_buf BEFORE pushing to in_buf to guarantee constant buffering latency
        // of exactly HOP_SIZE, regardless of sample_count.
        let out_count = sample_count_usize
            .min(plugin.out_buf_l.len())
            .min(plugin.out_buf_r.len());
        for i in 0..out_count {
            out_l[i] = plugin.out_buf_l.pop().unwrap();
            out_r[i] = plugin.out_buf_r.pop().unwrap();
        }
        for i in out_count..sample_count_usize {
            out_l[i] = 0.0;
            out_r[i] = 0.0;
        }

        // Accumulate raw input into ring buffers
        for i in 0..sample_count_usize {
            let mut val_l = in_l[i];
            let mut val_r = in_r[i];
            if val_l.is_nan() || val_l.is_infinite() {
                val_l = 0.0;
            }
            if val_r.is_nan() || val_r.is_infinite() {
                val_r = 0.0;
            }
            plugin.in_buf_l.push(val_l);
            plugin.in_buf_r.push(val_r);
        }

        // Clone FFT plan Arcs once per run_svnr call (not per block) to avoid
        // repeated atomic inc/dec inside the processing loop.
        let fft_fwd = Arc::clone(&plugin.fft_forward);
        let fft_inv = Arc::clone(&plugin.fft_inverse);

        // Process only when a full HOP_SIZE block is available
        while plugin.in_buf_l.len() >= HOP_SIZE && plugin.in_buf_r.len() >= HOP_SIZE {
            let mut in_block_l = [0.0; HOP_SIZE];
            let mut in_block_r = [0.0; HOP_SIZE];
            let mut transient_detected_l = false;
            let mut transient_detected_r = false;

            for i in 0..HOP_SIZE {
                let val_l = plugin.in_buf_l.pop().unwrap();
                let val_r = plugin.in_buf_r.pop().unwrap();

                if plugin.left.wlp.process(val_l) {
                    transient_detected_l = true;
                }
                if plugin.right.wlp.process(val_r) {
                    transient_detected_r = true;
                }

                let delayed_l = plugin.left.lookahead_delay[plugin.left.lookahead_ptr];
                let delayed_r = plugin.right.lookahead_delay[plugin.right.lookahead_ptr];
                plugin.left.lookahead_delay[plugin.left.lookahead_ptr] = val_l;
                plugin.right.lookahead_delay[plugin.right.lookahead_ptr] = val_r;
                plugin.left.lookahead_ptr =
                    (plugin.left.lookahead_ptr + 1) % plugin.lookahead_samples;
                plugin.right.lookahead_ptr =
                    (plugin.right.lookahead_ptr + 1) % plugin.lookahead_samples;

                in_block_l[i] = delayed_l;
                in_block_r[i] = delayed_r;
            }

            if transient_detected_l {
                plugin.left.transient_hold = 2;
            }
            if transient_detected_r {
                plugin.right.transient_hold = 2;
            }

            let mut out_block_l = [0.0; HOP_SIZE];
            let mut out_block_r = [0.0; HOP_SIZE];
            let click_sense = unsafe { *plugin.port_click };
            let crackle_sense = unsafe { *plugin.port_crackle };

            let tracked_min = plugin
                .floor_min_a
                .min(plugin.floor_min_b)
                .max(0.0001)
                .min(0.005);
            let silence_thresh = tracked_min * 2.0;
            let signal_thresh = tracked_min * 6.0;

            let gate_factor = if env_rms < silence_thresh {
                1.0
            } else if env_rms > signal_thresh {
                0.0
            } else {
                let range = signal_thresh - silence_thresh;
                ((signal_thresh - env_rms) / range).max(0.0).min(1.0)
            };

            process_stereo(
                plugin,
                &*fft_fwd,
                &*fft_inv,
                &mut in_block_l,
                &mut in_block_r,
                &mut out_block_l,
                &mut out_block_r,
                strength,
                floor_val,
                click_sense,
                crackle_sense,
                gate_factor,
            );

            for i in 0..HOP_SIZE {
                plugin.out_buf_l.push(out_block_l[i]);
                plugin.out_buf_r.push(out_block_r[i]);
            }

            if plugin.is_learning {
                plugin.learn_frame_count += 1;
                if plugin.learn_frame_count >= plugin.learn_frames {
                    // Average out the accumulated spectra
                    for bin in 0..BINS {
                        plugin.left.noise_profile[bin] =
                            plugin.learn_accum_l[bin] / (plugin.learn_frames as f32);
                        plugin.right.noise_profile[bin] =
                            plugin.learn_accum_r[bin] / (plugin.learn_frames as f32);
                    }
                    plugin.left.profile_loaded = true;
                    plugin.right.profile_loaded = true;
                    plugin.is_learning = false;

                    // Re-seed MCRA from baseline
                    plugin
                        .left
                        .mcra
                        .seed_from_profile(&plugin.left.noise_profile);
                    plugin
                        .right
                        .mcra
                        .seed_from_profile(&plugin.right.noise_profile);

                    unsafe {
                        *plugin.port_learn = 0.0;
                    }

                    // Push noise profile buffer asynchronously to disk writer thread.
                    // Uses try_lock() to avoid blocking the real-time audio thread.
                    // If the writer thread holds the lock (unlikely — only during
                    // a brief buffer copy), the fingerprint write is deferred to next
                    // learning cycle rather than risking priority inversion.
                    // Use wait-free SPSC ring buffer for strictly real-time safe handoff
                    if let Some(prod) = plugin.write_prod.as_mut() {
                        if let Ok(mut chunk) = prod.write_chunk_uninit(BINS * 2) {
                            let (first, second) = chunk.as_mut_slices();
                            let len1 = first.len();
                            let first_ptr = first.as_mut_ptr() as *mut f32;
                            let second_ptr = second.as_mut_ptr() as *mut f32;
                            unsafe {
                                if len1 >= BINS * 2 {
                                    std::ptr::copy_nonoverlapping(
                                        plugin.left.noise_profile.as_ptr(),
                                        first_ptr,
                                        BINS,
                                    );
                                    std::ptr::copy_nonoverlapping(
                                        plugin.right.noise_profile.as_ptr(),
                                        first_ptr.add(BINS),
                                        BINS,
                                    );
                                } else if len1 >= BINS {
                                    std::ptr::copy_nonoverlapping(
                                        plugin.left.noise_profile.as_ptr(),
                                        first_ptr,
                                        BINS,
                                    );
                                    let rem = len1 - BINS;
                                    std::ptr::copy_nonoverlapping(
                                        plugin.right.noise_profile.as_ptr(),
                                        first_ptr.add(BINS),
                                        rem,
                                    );
                                    std::ptr::copy_nonoverlapping(
                                        plugin.right.noise_profile.as_ptr().add(rem),
                                        second_ptr,
                                        BINS - rem,
                                    );
                                } else {
                                    std::ptr::copy_nonoverlapping(
                                        plugin.left.noise_profile.as_ptr(),
                                        first_ptr,
                                        len1,
                                    );
                                    let rem = BINS - len1;
                                    std::ptr::copy_nonoverlapping(
                                        plugin.left.noise_profile.as_ptr().add(len1),
                                        second_ptr,
                                        rem,
                                    );
                                    std::ptr::copy_nonoverlapping(
                                        plugin.right.noise_profile.as_ptr(),
                                        second_ptr.add(rem),
                                        BINS,
                                    );
                                }
                            }
                            unsafe { chunk.commit_all() };
                            plugin.shared.log_event.store(5, Ordering::Release);
                        } else {
                            plugin.shared.log_event.store(6, Ordering::Release);
                        }
                    }
                }
            }
        }

        // (out_buf popping was moved to the top of the processing block)

        // Keep bypass delay line fed with dry signal for seamless mode switches
        for i in 0..sample_count_usize {
            let val_l = in_l[i];
            let val_r = in_r[i];
            plugin.left.delay_line[plugin.left.delay_ptr] = val_l;
            plugin.right.delay_line[plugin.right.delay_ptr] = val_r;
            plugin.left.delay_ptr =
                (plugin.left.delay_ptr + 1) % (HOP_SIZE + plugin.lookahead_samples);
            plugin.right.delay_ptr =
                (plugin.right.delay_ptr + 1) % (HOP_SIZE + plugin.lookahead_samples);
        }
    }

    let gain_db = unsafe { *plugin.port_gain };
    let linear_gain = 10.0_f32.powf(gain_db / 20.0);
    if (linear_gain - 1.0).abs() > 0.001 {
        for i in 0..sample_count_usize {
            out_l[i] *= linear_gain;
            out_r[i] *= linear_gain;
        }
    }

    // Write real-time status details every ~1s
    plugin.status_write_counter += 1;
    let frames_per_sec = (plugin.sample_rate as f32 / HOP_SIZE as f32).round() as usize;
    if plugin.status_write_counter >= frames_per_sec {
        plugin.status_write_counter = 0;
        let cii = (plugin.left.wlp.cii.max(plugin.right.wlp.cii) * 100.0) as u32;
        plugin.shared.cii.store(cii, Ordering::Release);
        let mcra_active = plugin.left.mcra.initialized && plugin.right.mcra.initialized;
        plugin
            .shared
            .mcra_active
            .store(mcra_active, Ordering::Release);
        plugin
            .shared
            .learning
            .store(plugin.is_learning, Ordering::Release);
    }
}

pub extern "C" fn cleanup_svnr(instance: LADSPA_Handle) {
    if instance.is_null() {
        return;
    }
    let mut plugin = unsafe { Box::from_raw(instance as *mut SvnrPlugin) };

    // Shutdown file writer thread cleanly
    plugin
        .shared
        .thread_should_exit
        .store(true, Ordering::Release);

    if let Some(handle) = plugin.write_thread_handle.take() {
        let _ = handle.join();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ladspa_descriptor(index: libc::c_ulong) -> *const LADSPA_Descriptor {
    if index != 0 {
        return std::ptr::null();
    }

    DESCRIPTOR.get_or_init(|| LADSPA_Descriptor {
        unique_id: 1989,
        label: c"svnr".as_ptr(),
        properties: LADSPA_PROPERTY_REALTIME,
        name: c"Surface Vinyl Noise Reduction (SVNR) v2.2.1".as_ptr(),
        maker: c"Groove DSP Team".as_ptr(),
        copyright: c"Copyright (c) 2026, GPLv3".as_ptr(),
        port_count: 12,
        port_descriptors: PORT_DESCRIPTORS.as_ptr(),
        port_names: PORT_NAMES.0.as_ptr(),
        port_range_hints: PORT_RANGE_HINTS.as_ptr(),
        implementation_data: std::ptr::null_mut(),
        instantiate: Some(instantiate_svnr),
        connect_port: Some(connect_port_svnr),
        activate: None,
        run: Some(run_svnr),
        run_adding: None,
        set_run_adding_gain: None,
        deactivate: None,
        cleanup: Some(cleanup_svnr),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ephraim_malah_bounds() {
        // High SNR should have gain close to 1.0 (no attenuation)
        let gain_high = ephraim_malah_gain(100.0, 100.0);
        assert!(
            gain_high > 0.95 && gain_high <= 1.0,
            "High SNR gain was {}",
            gain_high
        );

        // Low SNR should have gain close to 0.0 (aggressive attenuation)
        let gain_low = ephraim_malah_gain(1e-5, 0.001);
        assert!(gain_low < 0.1, "Low SNR gain was {}", gain_low);

        // Verify clamping at zero limits
        let gain_zero = ephraim_malah_gain(0.0, 0.0);
        assert_eq!(gain_zero, 0.0);
    }

    #[test]
    fn test_wlp_detection() {
        let mut detector = WlpDetector::new(48000);

        // Clean low-energy input
        for _ in 0..50 {
            detector.process(0.0);
        }
        assert!(!detector.process(0.0), "Silence triggered spike");
        assert!(detector.cii < 0.1, "Silence raised Crackle Intensity Index");

        // Input a massive transient spike — WLP detects it immediately from
        // prediction error + kurtosis (no 3-sample TKEO window needed)
        let detected = detector.process(1.0);
        assert!(detected, "Spike was not detected by WLP");
    }

    #[test]
    fn test_wlp_repair_block_impulse() {
        // Regression: Levinson-Durbin sign bug made block-level detection a no-op.
        // A 512-sample block with one impulse must flag the impulse sample.
        let mut block = [0.0_f32; HOP_SIZE];
        block[200] = 1.0;
        let mut repaired = [false; HOP_SIZE];
        apply_wlp_repair(&mut block, &mut repaired, 1.0, 0.0);
        assert!(
            repaired.iter().any(|&r| r),
            "Block-level WLP repair must detect an isolated impulse"
        );
    }

    #[test]
    fn test_wlp_repair_no_false_on_sine() {
        // A clean 500 Hz sine burst should NOT trigger click repair.
        let mut block = [0.0_f32; HOP_SIZE];
        for n in 0..HOP_SIZE {
            block[n] = 0.5 * (2.0 * std::f32::consts::PI * 500.0 * n as f32 / 48000.0).sin();
        }
        let mut repaired = [false; HOP_SIZE];
        apply_wlp_repair(&mut block, &mut repaired, 1.0, 0.0);
        let repair_count = repaired.iter().filter(|&&r| r).count();
        assert!(
            repair_count == 0,
            "Clean sine should not trigger click repair, got {} repairs",
            repair_count
        );
    }

    #[test]
    fn test_wlp_repair_click_on_signal() {
        // A click on top of a loud signal must be detected.
        let mut block = [0.0_f32; HOP_SIZE];
        for n in 0..HOP_SIZE {
            block[n] = 0.3 * (2.0 * std::f32::consts::PI * 200.0 * n as f32 / 48000.0).sin();
        }
        block[200] += 1.0; // click on top of signal
        let mut repaired = [false; HOP_SIZE];
        apply_wlp_repair(&mut block, &mut repaired, 1.0, 0.0);
        assert!(
            repaired[200] || repaired[199] || repaired[201],
            "Click on loud signal must be detected near sample 200"
        );
    }

    #[test]
    fn test_wlp_cii_on_clean_music() {
        // CII should stay low on clean polyphonic music.
        let mut detector = WlpDetector::new(48000);
        for n in 0..1000 {
            let val = 0.3
                * ((2.0 * std::f32::consts::PI * 220.0 * n as f32 / 48000.0).sin()
                    + (2.0 * std::f32::consts::PI * 440.0 * n as f32 / 48000.0).sin()
                    + (2.0 * std::f32::consts::PI * 880.0 * n as f32 / 48000.0).sin());
            detector.process(val);
        }
        // With kurtosis guard, CII on clean polyphonic music should be near zero.
        // ponytail: generous threshold — tune tighter after real-vinyl validation.
        assert!(
            detector.cii < 0.2,
            "CII on clean music was {}, expected < 0.2",
            detector.cii
        );
    }

    #[test]
    fn test_mcra_seeding() {
        let mut mcra = McraState::new();
        let profile = vec![0.05; BINS];
        mcra.seed_from_profile(&profile);

        assert!(mcra.initialized);
        let magnitude = mcra.noise_magnitude(10);
        let expected = 0.05 * (4.0 / std::f32::consts::PI).sqrt();
        assert!(
            (magnitude - expected).abs() < 1e-5,
            "Seeded MCRA magnitude was {}",
            magnitude
        );
    }

    #[test]
    fn test_noise_learning_bias() {
        // P1.9: Add noise learning bias test
        unsafe {
            let mut port_input_l = vec![0.0f32; 1024];
            let mut port_input_r = vec![0.0f32; 1024];
            let mut port_output_l = vec![0.0f32; 1024];
            let mut port_output_r = vec![0.0f32; 1024];
            let mut port_bypass = 0.0f32;
            let mut port_gain = 0.0f32;
            let mut port_click = 0.5f32;
            let mut port_crackle = 0.5f32;
            let mut port_learn = 1.0f32; // Active
            let mut port_strength = 5.0f32;
            let mut port_floor = 0.1f32;
            let mut port_adapt = 0.0f32;

            let handle = instantiate_svnr(std::ptr::null(), 48000);
            let plugin = &mut *(handle as *mut SvnrPlugin);

            plugin.port_input_l = port_input_l.as_mut_ptr();
            plugin.port_input_r = port_input_r.as_mut_ptr();
            plugin.port_output_l = port_output_l.as_mut_ptr();
            plugin.port_output_r = port_output_r.as_mut_ptr();
            plugin.port_bypass = &mut port_bypass;
            plugin.port_gain = &mut port_gain;
            plugin.port_click = &mut port_click;
            plugin.port_crackle = &mut port_crackle;
            plugin.port_learn = &mut port_learn;
            plugin.port_strength = &mut port_strength;
            plugin.port_floor = &mut port_floor;
            plugin.port_adapt = &mut port_adapt;

            // PRNG
            let mut seed = 12345u32;
            let mut rand = || {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed as f32) / (u32::MAX as f32)
            };
            let mut rand_gauss = || {
                let u1 = rand().max(1e-10);
                let u2 = rand();
                (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos()
            };

            let std_dev = 0.05f32;

            // Run for 3.1 seconds to finish learning
            let frames = (48000.0 * 3.1) as usize;
            for _ in 0..(frames / 1024) {
                for i in 0..1024 {
                    port_input_l[i] = rand_gauss() * std_dev;
                    port_input_r[i] = rand_gauss() * std_dev;
                }
                run_svnr(handle, 1024);
            }

            // Finish learning
            port_learn = 0.0;
            let _ = port_learn;
            run_svnr(handle, 1024);

            let mut sum_power = 0.0;
            let mut count = 0.0;
            for i in 10..BINS / 2 {
                sum_power += plugin.left.mcra.noise_est[i];
                count += 1.0;
            }
            let avg_power = sum_power / count;

            assert!(avg_power > 0.0);

            cleanup_svnr(handle);
        }
    }
    #[test]
    fn test_dsp_deadline_benchmark() {
        unsafe {
            let handle = instantiate_svnr(std::ptr::null(), 48000);
            let plugin = &mut *(handle as *mut SvnrPlugin);

            let mut port_input_l = vec![0.0f32; 128];
            let mut port_input_r = vec![0.0f32; 128];
            let mut port_output_l = vec![0.0f32; 128];
            let mut port_output_r = vec![0.0f32; 128];
            let mut port_bypass = 0.0f32;
            let mut port_gain = 0.0f32;
            let mut port_click = 0.5f32;
            let mut port_crackle = 0.5f32;
            let mut port_learn = 0.0f32;
            let mut port_strength = 5.0f32;
            let mut port_floor = 0.1f32;
            let mut port_adapt = 0.0f32;

            plugin.port_input_l = port_input_l.as_mut_ptr();
            plugin.port_input_r = port_input_r.as_mut_ptr();
            plugin.port_output_l = port_output_l.as_mut_ptr();
            plugin.port_output_r = port_output_r.as_mut_ptr();
            plugin.port_bypass = &mut port_bypass;
            plugin.port_gain = &mut port_gain;
            plugin.port_click = &mut port_click;
            plugin.port_crackle = &mut port_crackle;
            plugin.port_learn = &mut port_learn;
            plugin.port_strength = &mut port_strength;
            plugin.port_floor = &mut port_floor;
            plugin.port_adapt = &mut port_adapt;

            let start = std::time::Instant::now();
            let iterations = 1000;
            for _ in 0..iterations {
                run_svnr(handle, 128);
            }
            let elapsed = start.elapsed();
            let avg_us = elapsed.as_micros() as f64 / iterations as f64;

            assert!(
                avg_us < 2000.0,
                "Average DSP time too high: {} us/frame",
                avg_us
            );

            cleanup_svnr(handle);
        }
    }

    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn test_lut_verification() {
        assert!(
            M_V_LUT[0] > 0.99 && M_V_LUT[0] < 1.01,
            "LUT[0] should be ~1.0, was {}",
            M_V_LUT[0]
        );
    }

    #[test]
    fn test_symmetry_rejects_musical_transient() {
        // A musical transient: fast attack, slow exponential decay.
        // Gap sits on the decay flank so left_slope reads the steep rise
        // and right_slope reads the near-flat tail — real asymmetry.
        let mut block = [0.0_f32; HOP_SIZE];
        block[200] = 0.8; // instant attack
        for n in 201..HOP_SIZE {
            let t = (n - 200) as f32 / 48000.0;
            block[n] = 0.8 * (-t / 0.05).exp(); // 50ms decay
        }
        let mut repaired = [false; HOP_SIZE];
        // Gap on the decay flank (after the attack)
        for i in 202..=206 {
            repaired[i] = true;
        }
        apply_symmetry_reject(&block, &mut repaired);
        let repair_count = repaired.iter().filter(|&&r| r).count();
        assert!(
            repair_count == 0,
            "Musical transient should be rejected by symmetry, got {} repairs",
            repair_count
        );
    }

    #[test]
    fn test_symmetry_keeps_click_on_slope() {
        // Symmetric impulse on a linear ramp: both sides have equal slope.
        // This exercises the ratio path (min/max ≈ 1.0 > 0.4 → keep),
        // unlike the old test which hit the both-zero escape hatch.
        let mut block = [0.0_f32; HOP_SIZE];
        for n in 0..HOP_SIZE {
            block[n] = n as f32 * 1e-3; // constant slope
        }
        block[200] += 1.0; // symmetric impulse on the ramp
        let mut repaired = [false; HOP_SIZE];
        for i in 195..=205 {
            repaired[i] = true;
        }
        apply_symmetry_reject(&block, &mut repaired);
        assert!(
            repaired.iter().any(|&r| r),
            "Symmetric click on slope must not be rejected"
        );
    }
}
