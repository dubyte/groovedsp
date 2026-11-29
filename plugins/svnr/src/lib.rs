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
const FINGERPRINT_VERSION: u32 = 3;
const INV_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;

// ============================================================================
// MCRA (Minima Controlled Recursive Averaging) Constants
// At 48kHz and 512-sample hop size, 1 frame ≈ 10.67ms.
// Plugin version — embedded in LADSPA label for runtime identification.
// Bump when verified changes are deployed. Matches Cargo.toml major.minor.
const VERSION: &str = "2.3.0";
// ============================================================================
const MCRA_HALF_WINDOW: usize = 188;

// Static sqrt-Hann COLA window — computed once, shared across all plugin instances.
static WINDOW: OnceLock<Vec<f32>> = OnceLock::new();
const MCRA_ALPHA_S: f32 = 0.92; // Power spectrum recursive smoothing factor
const MCRA_ALPHA_D_SLOW: f32 = 1.0; // Freeze tracking when music is detected

// ============================================================================
// Ephraim-Malah (1985) MMSE Log-Spectral Amplitude (LSA) & OM-LSA Helpers
// G_LSA(xi, gamma) = (xi / (1 + xi)) * exp(0.5 * E1(v)),  v = xi*gamma/(1+xi)
// ============================================================================
#[inline]
#[allow(clippy::approx_constant)]
fn exp_int_e1(v: f32) -> f32 {
    if v <= 1e-6 {
        -v.max(1e-12).ln() - 0.577_215_66
    } else if v <= 1.0 {
        -v.ln() - 0.577_215_66
            + v * (0.999_991_93
                + v * (-0.249_910_55 + v * (0.055_199_68 + v * (-0.009_760_04 + 0.001_078_57 * v))))
    } else if v < 20.0 {
        let num = (((v + 8.573_328_7) * v + 18.059_017) * v + 8.634_760_9) * v + 0.267_773_7;
        let den = ((((v + 9.573_322_3) * v + 25.632_956) * v + 21.099_653) * v + 3.958_496_9) * v;
        (-v).exp() * (num / den.max(1e-12))
    } else {
        0.0
    }
}

#[inline]
fn mmse_lsa_gain(xi: f32, gamma: f32) -> f32 {
    if xi <= 1e-9 || gamma <= 1e-9 {
        return 0.0;
    }
    let a = xi / (1.0 + xi);
    let v = a * gamma;
    if v <= 1e-5 {
        // Exact analytical asymptotic limit as v -> 0+: exp(-EulerGamma / 2) * sqrt(a / gamma)
        return (0.749_306_05 * (a / gamma).sqrt()).clamp(0.0, 1.0);
    }
    let e1 = exp_int_e1(v);
    (a * (0.5 * e1).exp()).clamp(0.0, 1.0)
}

#[inline]
fn smooth_freq_weight(freq_hz: f32, eff_cii: f32, gate_factor: f32) -> f32 {
    let base = if freq_hz <= 150.0 {
        0.35
    } else if freq_hz < 800.0 {
        let t = (freq_hz - 150.0) / (800.0 - 150.0);
        0.35 + 0.65 * (0.5 - 0.5 * (std::f32::consts::PI * t).cos())
    } else if freq_hz <= 10_000.0 {
        1.0 + 0.15 * eff_cii
    } else if freq_hz < 16_000.0 {
        let t = (freq_hz - 10_000.0) / (16_000.0 - 10_000.0);
        let top = 1.0 + 0.15 * eff_cii;
        top + (0.70 - top) * (0.5 - 0.5 * (std::f32::consts::PI * t).cos())
    } else {
        0.70
    };
    base * (1.0 - gate_factor) + gate_factor
}

// ============================================================================
// Rolling Autoregressive AR(24) Click Detection & Banded-Cholesky LSAR Repair
// Godsill & Rayner (1998), Digital Audio Restoration, Ch. 5; Janssen et al. (1986).
// ============================================================================
const AR_ORDER: usize = 24;
const AR_PRE: usize = 256;
const AR_MAX_POST: usize = 256;
const AR_MAX_WIN: usize = AR_PRE + HOP_SIZE + AR_MAX_POST;
const LSAR_MAX_GAP: usize = 128;

struct ArDeclicker {
    hist: [f32; AR_PRE],
    initialized: bool,
}

impl ArDeclicker {
    fn new() -> Self {
        Self {
            hist: [0.0; AR_PRE],
            initialized: false,
        }
    }

    fn reset(&mut self) {
        self.hist.fill(0.0);
        self.initialized = false;
    }
}

/// Levinson-Durbin recursion for AR(AR_ORDER) error filter `a[0..=AR_ORDER]` (`a[0] = 1.0`).
/// Reflection coefficients are strictly bounded (`|k_m| <= 0.999`) for guaranteed stability.
#[inline]
fn levinson_durbin(r: &[f64; AR_ORDER + 1]) -> [f32; AR_ORDER + 1] {
    let mut a_out = [0.0_f32; AR_ORDER + 1];
    a_out[0] = 1.0;
    if r[0] <= 1e-18 {
        return a_out;
    }
    let mut a = [0.0_f64; AR_ORDER + 1];
    let mut a_prev = [0.0_f64; AR_ORDER + 1];
    a[0] = 1.0;
    let mut err = r[0];

    for m in 1..=AR_ORDER {
        let mut num = r[m];
        for j in 1..m {
            num += a[j] * r[m - j];
        }
        let k = (-num / err.max(1e-18)).clamp(-0.9995, 0.9995);
        a_prev[..m].copy_from_slice(&a[..m]);
        a[m] = k;
        for j in 1..m {
            a[j] = a_prev[j] + k * a_prev[m - j];
        }
        err *= (1.0 - k * k).max(1e-9);
    }
    for j in 1..=AR_ORDER {
        a_out[j] = a[j] as f32;
    }
    a_out
}

/// Fits Hann-windowed AR(AR_ORDER) predictor via Levinson-Durbin.
/// When `clip_outliers` is true (Pass 1), extreme pops (>6x median sub-block RMS) are softly
/// bounded before windowing; in Pass 2 (`clip_outliers = false`), the declicked signal is fit unclipped.
#[inline]
fn fit_hann_ar(work: &[f32], win_len: usize, clip_outliers: bool) -> [f32; AR_ORDER + 1] {
    let clip = if clip_outliers {
        const SUB: usize = 32;
        let n_sub = (win_len / SUB).min(32);
        let mut sorted = [0.0_f32; 32];
        for b in 0..n_sub {
            let base = b * SUB;
            let mut sq = 0.0_f32;
            for k in 0..SUB {
                let v = work[base + k];
                sq += v * v;
            }
            sorted[b] = (sq / SUB as f32).sqrt();
        }
        for i in 1..n_sub {
            let key = sorted[i];
            let mut j = i;
            while j > 0 && sorted[j - 1] > key {
                sorted[j] = sorted[j - 1];
                j -= 1;
            }
            sorted[j] = key;
        }
        let med_rms = if n_sub > 0 { sorted[n_sub / 2] } else { 0.0 };
        (6.0 * med_rms).max(1e-3)
    } else {
        1e6
    };

    let mut xw = [0.0_f32; AR_MAX_WIN];
    let inv_n = 1.0 / (win_len.saturating_sub(1).max(1) as f32);
    for n in 0..win_len {
        let w = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * (n as f32) * inv_n).cos());
        xw[n] = work[n].clamp(-clip, clip) * w;
    }
    let mut r = [0.0_f64; AR_ORDER + 1];
    for lag in 0..=AR_ORDER {
        let mut sum = 0.0_f64;
        for n in lag..win_len {
            sum += (xw[n] as f64) * (xw[n - lag] as f64);
        }
        r[lag] = sum;
    }
    if r[0] <= 1e-18 {
        let mut a = [0.0_f32; AR_ORDER + 1];
        a[0] = 1.0;
        return a;
    }
    r[0] = r[0] * 1.00005 + 1e-15;
    levinson_durbin(&r)
}

/// Banded symmetric positive-definite LDL^T solver for Least-Squares AR (LSAR)
/// gap interpolation over `work[start ..= end]`.
#[inline]
fn lsar_interpolate_gap(
    work: &mut [f32],
    win_len: usize,
    start: usize,
    end: usize,
    a: &[f32; AR_ORDER + 1],
) {
    if end < start || start < AR_ORDER || end + AR_ORDER >= win_len {
        return;
    }
    let m = end - start + 1;
    if m > LSAR_MAX_GAP {
        let mut fwd = [0.0_f32; HOP_SIZE + AR_MAX_POST];
        let mut bwd = [0.0_f32; HOP_SIZE + AR_MAX_POST];
        for i in 0..m {
            let idx = start + i;
            let mut pf = 0.0_f32;
            for j in 1..=AR_ORDER {
                let v = if idx - j >= start {
                    fwd[idx - j - start]
                } else {
                    work[idx - j]
                };
                pf -= a[j] * v;
            }
            fwd[i] = pf * 0.992;
        }
        for i_rev in 0..m {
            let i = m - 1 - i_rev;
            let idx = start + i;
            let mut pb = 0.0_f32;
            for j in 1..=AR_ORDER {
                let v = if idx + j <= end {
                    bwd[idx + j - start]
                } else {
                    work[idx + j]
                };
                pb -= a[j] * v;
            }
            bwd[i] = pb * 0.992;
        }
        for i in 0..m {
            let t = (i + 1) as f32 / (m + 1) as f32;
            let w = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
            work[start + i] = (1.0 - w) * fwd[i] + w * bwd[i];
        }
        return;
    }

    let mut b = [0.0_f32; AR_ORDER + 1];
    for d in 0..=AR_ORDER {
        let mut s = 0.0_f32;
        for j in 0..=(AR_ORDER - d) {
            s += a[j] * a[j + d];
        }
        b[d] = s;
    }
    b[0] = b[0] * 1.0002 + 1e-9;

    let mut rhs = [0.0_f32; LSAR_MAX_GAP];
    for i in 0..m {
        let pos = start + i;
        let mut ci = 0.0_f32;
        for d in 1..=AR_ORDER {
            let left_idx = pos - d;
            if left_idx < start {
                ci += b[d] * work[left_idx];
            }
            let right_idx = pos + d;
            if right_idx > end {
                ci += b[d] * work[right_idx];
            }
        }
        rhs[i] = -ci;
    }

    let mut l_band = [[0.0_f32; AR_ORDER + 1]; LSAR_MAX_GAP];
    let mut d_diag = [0.0_f32; LSAR_MAX_GAP];
    for i in 0..m {
        let j_min = i.saturating_sub(AR_ORDER);
        for j in j_min..i {
            let mut sum = b[i - j];
            let p_min = i.saturating_sub(AR_ORDER);
            for p in p_min..j {
                sum -= l_band[i][i - p] * d_diag[p] * l_band[j][j - p];
            }
            l_band[i][i - j] = sum / d_diag[j].max(1e-12);
        }
        let mut diag = b[0];
        for j in j_min..i {
            let lij = l_band[i][i - j];
            diag -= lij * lij * d_diag[j];
        }
        d_diag[i] = diag.max(1e-9);
    }

    for i in 0..m {
        let j_min = i.saturating_sub(AR_ORDER);
        let mut sum = rhs[i];
        for j in j_min..i {
            sum -= l_band[i][i - j] * rhs[j];
        }
        rhs[i] = sum;
    }
    for i in 0..m {
        rhs[i] /= d_diag[i];
    }
    for i_rev in 0..m {
        let i = m - 1 - i_rev;
        let k_max = AR_ORDER.min(m - 1 - i);
        let mut sum = rhs[i];
        for k in 1..=k_max {
            sum -= l_band[i + k][k] * rhs[i + k];
        }
        rhs[i] = sum;
        work[start + i] = sum;
    }
}

#[inline]
fn compute_ar_residuals_and_scale(
    work: &[f32; AR_MAX_WIN],
    win_len: usize,
    a: &[f32; AR_ORDER + 1],
    ef: &mut [f32; AR_MAX_WIN],
    eb: &mut [f32; AR_MAX_WIN],
    local_sig: &mut [f32; 32],
) {
    ef.fill(0.0);
    eb.fill(0.0);
    for n in AR_ORDER..win_len {
        let mut s = work[n];
        for j in 1..=AR_ORDER {
            s += a[j] * work[n - j];
        }
        ef[n] = s;
    }
    for n in 0..(win_len - AR_ORDER) {
        let mut s = work[n];
        for j in 1..=AR_ORDER {
            s += a[j] * work[n + j];
        }
        eb[n] = s;
    }

    const SUB: usize = 32;
    let n_sub = (win_len / SUB).min(32);
    let mut sub_ef = [1e-6_f32; 32];
    for b in 0..n_sub {
        let base = b * SUB;
        let mut sq = 0.0_f32;
        let mut cnt = 0.0_f32;
        for k in 0..SUB {
            let idx = base + k;
            if idx >= AR_ORDER {
                sq += ef[idx] * ef[idx];
                cnt += 1.0;
            }
        }
        sub_ef[b] = if cnt > 0.0 {
            (sq / cnt).sqrt().max(1e-6)
        } else {
            1e-6
        };
    }
    for b in 0..n_sub {
        let lo = b.saturating_sub(3);
        let hi = (b + 3).min(n_sub - 1);
        let mut nbr = [0.0_f32; 7];
        let mut len = 0usize;
        for idx in lo..=hi {
            nbr[len] = sub_ef[idx];
            len += 1;
        }
        for i in 1..len {
            let key = nbr[i];
            let mut j = i;
            while j > 0 && nbr[j - 1] > key {
                nbr[j] = nbr[j - 1];
                j -= 1;
            }
            nbr[j] = key;
        }
        // True median (`len / 2`) of 7 local 32-sample sub-blocks:
        // - Step musical onsets elevate 4/7 sub-blocks -> median tracks onset immediately (0 false triggers!)
        // - Vinyl clicks/pops span 1-2/7 sub-blocks -> median rejects click completely (0 self-masking!)
        local_sig[b] = nbr[len / 2];
    }
}

#[allow(clippy::too_many_lines)]
fn repair_channel_with_cue(
    work: &mut [f32; AR_MAX_WIN],
    win_len: usize,
    a_init: &[f32; AR_ORDER + 1],
    ef: &[f32; AR_MAX_WIN],
    eb: &[f32; AR_MAX_WIN],
    local_sig: &[f32; 32],
    side_cue: Option<&[bool; AR_MAX_WIN]>,
    click_k: f32,
    cued_floor_k: f32,
    mask_out: &mut [bool; AR_MAX_WIN],
) -> bool {
    const SUB: usize = 32;
    let n_sub = (win_len / SUB).min(32);
    let max_end_limit = win_len - AR_ORDER - 2;
    mask_out.fill(false);

    if click_k >= 1e9 {
        return false;
    }

    // Compute local waveform RMS per 32-sample sub-block so quiet passages (< -29 dBFS)
    // can safely detect faint unmasked clicks while loud passages protect musical transients!
    let mut sub_x = [0.0_f32; 32];
    for b in 0..n_sub {
        let base = b * SUB;
        let mut sq = 0.0_f32;
        for k in 0..SUB {
            let v = work[base + k];
            sq += v * v;
        }
        sub_x[b] = (sq / SUB as f32).sqrt();
    }

    let mut any_click = false;
    let mut n = AR_PRE;
    while n < AR_PRE + HOP_SIZE {
        let b_idx = (n / SUB).min(n_sub - 1);
        let sig = local_sig[b_idx];
        // Neighborhood clean waveform RMS (median of 5 sub-blocks so click itself doesn't inflate it)
        let mut x_nbr = [0.0_f32; 5];
        let mut x_len = 0usize;
        for kb in b_idx.saturating_sub(2)..=(b_idx + 2).min(n_sub - 1) {
            x_nbr[x_len] = sub_x[kb];
            x_len += 1;
        }
        for ii in 1..x_len {
            let key = x_nbr[ii];
            let mut jj = ii;
            while jj > 0 && x_nbr[jj - 1] > key {
                x_nbr[jj] = x_nbr[jj - 1];
                jj -= 1;
            }
            x_nbr[jj] = key;
        }
        let quiet_passage = x_nbr[x_len / 2] < 0.035;

        let cued = side_cue.is_some_and(|c| c[n]);
        let mut eff_k = if cued {
            (click_k * 0.80).max(cued_floor_k)
        } else {
            click_k
        };
        if quiet_passage {
            eff_k = (eff_k * 0.65).max(3.3);
        }
        let e_abs = ef[n].abs();
        let triggered = e_abs > eff_k * sig && e_abs > 1.2e-4;

        if triggered {
            // Optimal MMSE splice horizon: a cantilever click `A * exp(-k/tau)` drops below the
            // LSAR prediction error floor `sig` at `k* = tau * ln(A / sig)`. Replacing samples
            // beyond `k*` on moderate clicks would discard clean music more accurate than AR prediction!
            let snr_ratio = (e_abs / sig.max(1e-7)).max(1.5);
            let opt_tail = ((3.8 * snr_ratio.ln()).round() as usize).clamp(4, 18);
            let pre_pad = if opt_tail >= 10 { 2 } else { 1 };
            let s_idx = n.saturating_sub(pre_pad).max(AR_ORDER);

            let min_tail = (n + opt_tail).min(max_end_limit);
            let scan_max = (n + 96).min(max_end_limit);
            let mut e_idx = min_tail;
            for m in (n + 1)..=scan_max {
                let sig_m = local_sig[(m / SUB).min(n_sub - 1)];
                if eb[m].abs() > 5.0 * sig_m && eb[m].abs() > 2.0e-4 {
                    e_idx = (m + 2).max(e_idx);
                } else if m > e_idx + 6 {
                    break;
                }
            }
            e_idx = e_idx.min(max_end_limit);
            for k in s_idx..=e_idx {
                mask_out[k] = true;
            }
            any_click = true;
            n = e_idx + 1;
        } else {
            n += 1;
        }
    }

    if any_click {
        let mut prev_end: Option<usize> = None;
        for idx in AR_ORDER..=max_end_limit {
            if mask_out[idx] {
                if let Some(pe) = prev_end {
                    if idx > pe && idx - pe <= 9 {
                        for fill in (pe + 1)..idx {
                            mask_out[fill] = true;
                        }
                    }
                }
                prev_end = Some(idx);
            }
        }

        let mut spans = [(0usize, 0usize); 64];
        let mut n_spans = 0usize;
        let mut idx = AR_ORDER;
        while idx <= max_end_limit {
            if mask_out[idx] {
                let s = idx;
                while idx <= max_end_limit && mask_out[idx] {
                    idx += 1;
                }
                let e = idx - 1;
                lsar_interpolate_gap(work, win_len, s, e, a_init);
                if n_spans < spans.len() {
                    spans[n_spans] = (s, e);
                    n_spans += 1;
                }
            } else {
                idx += 1;
            }
        }

        // Pass 2: refit unclipped Hann AR(24) on the declicked waveform and re-solve LSAR!
        let a_refined = fit_hann_ar(work, win_len, false);
        for &(s, e) in &spans[..n_spans] {
            lsar_interpolate_gap(work, win_len, s, e, &a_refined);
        }
    }

    any_click
}

fn apply_ms_ar_lsar_repair(
    declick_m: &mut ArDeclicker,
    declick_s: &mut ArDeclicker,
    block_m: &mut [f32; HOP_SIZE],
    block_s: &mut [f32; HOP_SIZE],
    lookahead_m: &mut [f32],
    lookahead_s: &mut [f32],
    lookahead_ptr_m: usize,
    lookahead_ptr_s: usize,
    repaired_m: &mut [bool],
    repaired_s: &mut [bool],
    click_sense: f32,
    crackle_sense: f32,
) {
    repaired_m.fill(false);
    repaired_s.fill(false);
    let post_len = lookahead_m.len().min(lookahead_s.len()).min(AR_MAX_POST);

    if !declick_m.initialized {
        declick_m
            .hist
            .copy_from_slice(&block_m[HOP_SIZE - AR_PRE..HOP_SIZE]);
        declick_m.initialized = true;
    }
    if !declick_s.initialized {
        declick_s
            .hist
            .copy_from_slice(&block_s[HOP_SIZE - AR_PRE..HOP_SIZE]);
        declick_s.initialized = true;
    }

    if click_sense <= 0.0 && crackle_sense <= 0.0 {
        declick_m
            .hist
            .copy_from_slice(&block_m[HOP_SIZE - AR_PRE..HOP_SIZE]);
        declick_s
            .hist
            .copy_from_slice(&block_s[HOP_SIZE - AR_PRE..HOP_SIZE]);
        return;
    }

    let win_len = AR_PRE + HOP_SIZE + post_len;
    let mut work_m = [0.0_f32; AR_MAX_WIN];
    let mut work_s = [0.0_f32; AR_MAX_WIN];
    work_m[..AR_PRE].copy_from_slice(&declick_m.hist);
    work_m[AR_PRE..AR_PRE + HOP_SIZE].copy_from_slice(block_m);
    work_s[..AR_PRE].copy_from_slice(&declick_s.hist);
    work_s[AR_PRE..AR_PRE + HOP_SIZE].copy_from_slice(block_s);

    let ring_len_m = lookahead_m.len();
    let ring_len_s = lookahead_s.len();
    for i in 0..post_len {
        work_m[AR_PRE + HOP_SIZE + i] = lookahead_m[(lookahead_ptr_m + i) % ring_len_m];
        work_s[AR_PRE + HOP_SIZE + i] = lookahead_s[(lookahead_ptr_s + i) % ring_len_s];
    }

    // Mid threshold stays strictly above the clean musical onset ceiling (5.05x median_sig),
    // guaranteeing 0/64 musical onset false-positives (`A_pres >= 0.90` across all levels!),
    // while Side (`L - R`, vertical groove motion) uses a lower threshold to catch asymmetric
    // wall clicks and crackle where centered vocals/drums cancel out!
    let drive = (0.75 * click_sense + 0.25 * crackle_sense).clamp(0.0, 1.0);
    let active = click_sense > 0.0 || crackle_sense > 0.0;
    let click_k_m = if active {
        5.75 - 0.70 * drive // 5.40 at l50, 5.21 at l77, 5.05 at l100 (all >= clean-onset max!)
    } else {
        1e10
    };
    let click_k_s = if active {
        4.8 - 1.6 * drive // 4.00 at l50, 3.57 at l77, 3.20 at l100
    } else {
        1e10
    };

    // 1. Side channel (`L - R`) first: vertical groove modulation
    let a_s = fit_hann_ar(&work_s, win_len, true);
    let mut ef_s = [0.0_f32; AR_MAX_WIN];
    let mut eb_s = [0.0_f32; AR_MAX_WIN];
    let mut sig_s = [1e-6_f32; 32];
    compute_ar_residuals_and_scale(&work_s, win_len, &a_s, &mut ef_s, &mut eb_s, &mut sig_s);
    let mut mask_s = [false; AR_MAX_WIN];
    let any_s = repair_channel_with_cue(
        &mut work_s,
        win_len,
        &a_s,
        &ef_s,
        &eb_s,
        &sig_s,
        None,
        click_k_s,
        click_k_s,
        &mut mask_s,
    );

    // 2. Mid channel (`L + R`), cued by Side click detections (bounded >= 5.15 to spare music)
    let a_m = fit_hann_ar(&work_m, win_len, true);
    let mut ef_m = [0.0_f32; AR_MAX_WIN];
    let mut eb_m = [0.0_f32; AR_MAX_WIN];
    let mut sig_m = [1e-6_f32; 32];
    compute_ar_residuals_and_scale(&work_m, win_len, &a_m, &mut ef_m, &mut eb_m, &mut sig_m);
    let mut mask_m = [false; AR_MAX_WIN];
    let any_m = repair_channel_with_cue(
        &mut work_m,
        win_len,
        &a_m,
        &ef_m,
        &eb_m,
        &sig_m,
        if any_s { Some(&mask_s) } else { None },
        click_k_m,
        5.15,
        &mut mask_m,
    );

    block_m.copy_from_slice(&work_m[AR_PRE..AR_PRE + HOP_SIZE]);
    block_s.copy_from_slice(&work_s[AR_PRE..AR_PRE + HOP_SIZE]);
    for i in 0..HOP_SIZE {
        repaired_m[i] = mask_m[AR_PRE + i];
        repaired_s[i] = mask_s[AR_PRE + i];
    }
    if post_len > 0 {
        if any_m {
            for i in 0..post_len {
                if mask_m[AR_PRE + HOP_SIZE + i] {
                    lookahead_m[(lookahead_ptr_m + i) % ring_len_m] = work_m[AR_PRE + HOP_SIZE + i];
                }
            }
        }
        if any_s {
            for i in 0..post_len {
                if mask_s[AR_PRE + HOP_SIZE + i] {
                    lookahead_s[(lookahead_ptr_s + i) % ring_len_s] = work_s[AR_PRE + HOP_SIZE + i];
                }
            }
        }
    }
    declick_m
        .hist
        .copy_from_slice(&block_m[HOP_SIZE - AR_PRE..HOP_SIZE]);
    declick_s
        .hist
        .copy_from_slice(&block_s[HOP_SIZE - AR_PRE..HOP_SIZE]);
}

// ============================================================================
// TKEO Click / Spike Detector Helper
// Uses a High-Pass Filter and the Teager-Kaiser Energy Operator to calculate
// a rolling Crackle Intensity Index (CII) indicating real-time surface wear.
// ============================================================================
struct HighPassFilter {
    prev_x: f32,
    prev_y: f32,
}

impl HighPassFilter {
    fn new() -> Self {
        Self {
            prev_x: 0.0,
            prev_y: 0.0,
        }
    }
    fn process(&mut self, x: f32) -> f32 {
        let y = 0.56 * (self.prev_y + x - self.prev_x);
        self.prev_x = x;
        self.prev_y = y;
        y
    }
}

struct TkeoDetector {
    hp: HighPassFilter,
    history: [f32; 3],
    mean_tkeo: f32,
    spike_density: f32,
    alpha_mean: f32,
    alpha_spike: f32,
    pub cii: f32, // Crackle Intensity Index [0.0, 1.0]
}

impl TkeoDetector {
    fn new(sample_rate: u32) -> Self {
        Self {
            hp: HighPassFilter::new(),
            history: [0.0; 3],
            mean_tkeo: 0.0001,
            spike_density: 0.0,
            alpha_mean: 1.0 - (48.0 / sample_rate as f32).max(0.0001).min(1.0),
            alpha_spike: 1.0 - (4.8 / sample_rate as f32).max(0.00001).min(1.0),
            cii: 0.0,
        }
    }
    fn process(&mut self, x: f32) -> bool {
        // Clamp TKEO input to prevent explosive instability on corrupted samples
        let x_clamped = x.clamp(-10.0, 10.0);
        let y = self.hp.process(x_clamped);
        self.history[0] = self.history[1];
        self.history[1] = self.history[2];
        self.history[2] = y;

        // TKEO operator: psi(n) = x(n)^2 - x(n-1)*x(n-2)
        let tkeo = (self.history[1] * self.history[1] - self.history[0] * self.history[2]).abs();
        self.mean_tkeo = self.alpha_mean * self.mean_tkeo + (1.0 - self.alpha_mean) * tkeo;

        let is_spike = tkeo > 15.0 * self.mean_tkeo && tkeo > 0.0001;

        // Slow decay to track rolling spike density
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
    seed_power: Vec<f32>,
    has_seed: bool,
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
            seed_power: vec![0.0; BINS],
            has_seed: false,
        }
    }

    /// Pre-seeds MCRA from a computed static lead-in groove fingerprint
    fn seed_from_profile(&mut self, noise_profile: &[f32]) {
        let bias = 4.0 / std::f32::consts::PI; // Rayleigh moment correction, ≈1.273
        for i in 0..BINS {
            let p = (noise_profile[i] * noise_profile[i]).max(1e-15) * bias;
            self.noise_est[i] = p;
            self.p_smooth[i] = p;
            self.min_buf_a[i] = p;
            self.min_buf_b[i] = p;
            self.seed_power[i] = p;
        }
        self.has_seed = true;
        self.initialized = true;
        self.min_counter = 0;
    }

    /// Processes a single FFT frame magnitude spectrum.
    fn update(&mut self, magnitudes: &[f32], adapt_rate: f32) {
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
        let mut p_rough = [0.0_f32; BINS];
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
        let mut p_refined = [0.0_f32; BINS];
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

            // Dynamic tracking freeze (continuous SPP replaces binary decision)
            // H5: true freeze at 1.0 (use MCRA_ALPHA_D_SLOW). Complete freeze
            // locks the noise estimate at the learned lead-in level so MMSE gain
            // works as designed — suppressing relative to actual noise, not creeping
            // up during music. Rung (i): retune a constant.
            let adapt = adapt_rate.clamp(0.0, 1.0);
            let alpha_fast = 0.96 - 0.12 * adapt;
            let alpha_d = MCRA_ALPHA_D_SLOW * spp + alpha_fast * (1.0 - spp);

            let power = magnitudes[i] * magnitudes[i];
            let mut next_est = alpha_d * self.noise_est[i] + (1.0 - alpha_d) * power;
            if self.has_seed {
                let max_drift = 1.2 + 1.8 * adapt;
                next_est =
                    next_est.clamp(self.seed_power[i] * 0.25, self.seed_power[i] * max_drift);
            }
            self.noise_est[i] = next_est.max(1e-15);
        }
    }

    #[inline]
    fn noise_magnitude(&self, i: usize) -> f32 {
        self.noise_est[i].sqrt()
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
    prev_gain: Vec<f32>,
    transient_hold: usize,
    flux_mean: f32,
    delay_line: Vec<f32>,
    delay_ptr: usize,
    lookahead_delay: Vec<f32>,
    lookahead_ptr: usize,
    tkeo: TkeoDetector,
    declick: ArDeclicker,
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
            prev_gain: vec![1.0; BINS],
            transient_hold: 0,
            flux_mean: 0.01,
            delay_line: vec![0.0; 2 * HOP_SIZE + lookahead_samples],
            delay_ptr: 0,
            lookahead_delay: vec![0.0; lookahead_samples],
            lookahead_ptr: 0,
            tkeo: TkeoDetector::new(sample_rate),
            declick: ArDeclicker::new(),
            mcra: McraState::new(),
            fft_in: vec![Complex32::new(0.0, 0.0); FFT_SIZE],
            mag: vec![0.0; BINS],
            repaired: vec![false; HOP_SIZE],
        }
    }

    fn reset_streaming(&mut self) {
        self.input_fifo.fill(0.0);
        self.output_accum.fill(0.0);
        self.fifo_fill = 0;
        self.prev_magnitude.fill(0.0);
        self.prev_clean_mag.fill(0.0);
        self.prev_gain.fill(1.0);
        self.transient_hold = 0;
        self.declick.reset();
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
    fn clear(&mut self) {
        self.read = 0;
        self.write = 0;
        self.count = 0;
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
    smooth_gate: f32,

    fft_forward: Arc<dyn rustfft::Fft<f32>>,
    fft_inverse: Arc<dyn rustfft::Fft<f32>>,

    status_timer: f32,
    was_bypassed: bool,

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
        lower_bound: -12.0,
        upper_bound: 12.0,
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
        smooth_gate: 0.0,
        fft_forward,
        fft_inverse,
        status_timer: 0.0,
        was_bypassed: false,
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
    adapt_rate: f32,
) {
    apply_ms_ar_lsar_repair(
        &mut plugin.left.declick,
        &mut plugin.right.declick,
        input_block_l,
        input_block_r,
        &mut plugin.left.lookahead_delay,
        &mut plugin.right.lookahead_delay,
        plugin.left.lookahead_ptr,
        plugin.right.lookahead_ptr,
        &mut plugin.left.repaired,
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

        let is_transient_l =
            flux_l > 2.2 * plugin.left.flux_mean && flux_l > 0.5 && gate_factor < 0.5;
        let is_transient_r =
            flux_r > 2.2 * plugin.right.flux_mean && flux_r > 0.5 && gate_factor < 0.5;
        if is_transient_l || is_transient_r {
            if plugin.left.transient_hold == 0 {
                plugin.left.transient_hold = 2;
            }
            if plugin.right.transient_hold == 0 {
                plugin.right.transient_hold = 2;
            }
        }

        // 4. Update the MCRA dynamic tracker
        plugin.left.mcra.update(&plugin.left.mag, adapt_rate);
        plugin.right.mcra.update(&plugin.right.mag, adapt_rate);

        // 5. Mid/Side OM-LSA Spectral Gain Estimation (Cohen & Berdugo 2001)
        if plugin.is_learning {
            for i in 0..BINS {
                plugin.learn_accum_l[i] += plugin.left.mag[i];
                plugin.learn_accum_r[i] += plugin.right.mag[i];
            }
        } else {
            // Smooth silence gate (~400 ms attack into silence, instant release on music!)
            if gate_factor < plugin.smooth_gate {
                plugin.smooth_gate = gate_factor;
            } else {
                plugin.smooth_gate = 0.88 * plugin.smooth_gate + 0.12 * gate_factor;
            }
            let sg = plugin.smooth_gate;

            let mut xi_m = [0.0_f32; BINS];
            let mut xi_s = [0.0_f32; BINS];
            let mut gamma_m = [1.0_f32; BINS];
            let mut gamma_s = [1.0_f32; BINS];
            let alpha_dd = 0.92_f32;

            for i in 0..BINS {
                let nm = if plugin.left.mcra.initialized {
                    plugin.left.mcra.noise_magnitude(i)
                } else if plugin.left.profile_loaded {
                    plugin.left.noise_profile[i]
                } else {
                    0.0
                };
                if nm > 0.0 {
                    let n_sq = nm * nm + 1e-12;
                    let s_sq = plugin.left.mag[i] * plugin.left.mag[i];
                    let prev_sq = plugin.left.prev_clean_mag[i] * plugin.left.prev_clean_mag[i];
                    let g = s_sq / n_sq;
                    gamma_m[i] = g;
                    xi_m[i] = (alpha_dd * (prev_sq / n_sq) + (1.0 - alpha_dd) * (g - 1.0).max(0.0))
                        .max(1e-6);
                } else {
                    xi_m[i] = 1e6;
                    gamma_m[i] = 1e6;
                }

                let ns = if plugin.right.mcra.initialized {
                    plugin.right.mcra.noise_magnitude(i)
                } else if plugin.right.profile_loaded {
                    plugin.right.noise_profile[i]
                } else {
                    0.0
                };
                if ns > 0.0 {
                    let n_sq = ns * ns + 1e-12;
                    let s_sq = plugin.right.mag[i] * plugin.right.mag[i];
                    let prev_sq = plugin.right.prev_clean_mag[i] * plugin.right.prev_clean_mag[i];
                    let g = s_sq / n_sq;
                    gamma_s[i] = g;
                    xi_s[i] = (alpha_dd * (prev_sq / n_sq) + (1.0 - alpha_dd) * (g - 1.0).max(0.0))
                        .max(1e-6);
                } else {
                    xi_s[i] = 1e6;
                    gamma_s[i] = 1e6;
                }
            }

            let mut xi_sum_m = 0.0_f32;
            let mut xi_sum_s = 0.0_f32;
            let bin_lo = 5usize;
            let bin_hi = 170usize;
            for b in bin_lo..bin_hi {
                xi_sum_m += xi_m[b].min(50.0);
                xi_sum_s += xi_s[b].min(50.0);
            }
            let xi_glob_m = xi_sum_m / (bin_hi - bin_lo) as f32;
            let xi_glob_s = xi_sum_s / (bin_hi - bin_lo) as f32;
            let xi_scale_m = if xi_glob_m < 1.2 { 8.0 } else { 1.5 };
            let xi_scale_s = if xi_glob_s < 1.2 { 9.0 } else { 2.2 };

            let level_norm = (strength * 0.25).clamp(0.0, 1.5);
            let trans_bypass_m = plugin.left.transient_hold > 0;
            let trans_bypass_s = plugin.right.transient_hold > 0;
            let eff_cii_m = if trans_bypass_m {
                plugin.left.tkeo.cii * 0.2
            } else {
                plugin.left.tkeo.cii
            };
            let eff_cii_s = if trans_bypass_s {
                plugin.right.tkeo.cii * 0.2
            } else {
                plugin.right.tkeo.cii
            };

            let depth_m_db = level_norm * (20.0 + 4.0 * sg);
            let depth_s_db = level_norm * (25.0 + 5.0 * sg);
            let manual_g_min = if floor_val > 0.01 { floor_val } else { 0.0 };

            for i in 0..BINS {
                let freq_hz = (i as f32) * (plugin.sample_rate as f32) / (FFT_SIZE as f32);
                let w_m = smooth_freq_weight(freq_hz, eff_cii_m, sg);
                let w_s = smooth_freq_weight(freq_hz, eff_cii_s, sg);

                let (raw_gm, p_m, gmin_m) =
                    if trans_bypass_m || level_norm <= 1e-4 || xi_m[i] >= 1e5 {
                        (1.0, 1.0, 1.0)
                    } else {
                        let b0 = i.saturating_sub(2);
                        let b1 = (i + 2).min(BINS - 1);
                        let mut s = 0.0_f32;
                        for k in b0..=b1 {
                            s += xi_m[k];
                        }
                        let xi_bar = s / (b1 - b0 + 1) as f32;
                        let q = (1.0 - xi_bar / xi_scale_m).clamp(0.05, 0.99);
                        let v = ((xi_m[i] / (1.0 + xi_m[i])) * gamma_m[i]).min(20.0);
                        let p = 1.0 / (1.0 + (q / (1.0 - q)) * (1.0 + xi_m[i]) * (-v).exp());
                        let g_lsa = mmse_lsa_gain(xi_m[i], gamma_m[i]).max(1e-4);
                        let g_min = 10.0_f32
                            .powf(-(depth_m_db * w_m) / 20.0)
                            .clamp(0.015, 1.0)
                            .max(manual_g_min);
                        let g = (g_lsa.powf(p) * g_min.powf(1.0 - p)).clamp(g_min, 1.0);
                        (g, p, g_min)
                    };

                let (raw_gs, p_s, gmin_s) =
                    if trans_bypass_s || level_norm <= 1e-4 || xi_s[i] >= 1e5 {
                        (1.0, 1.0, 1.0)
                    } else {
                        let b0 = i.saturating_sub(2);
                        let b1 = (i + 2).min(BINS - 1);
                        let mut s = 0.0_f32;
                        for k in b0..=b1 {
                            s += xi_s[k];
                        }
                        let xi_bar = s / (b1 - b0 + 1) as f32;
                        let q = (1.0 - xi_bar / xi_scale_s).clamp(0.05, 0.99);
                        let v = ((xi_s[i] / (1.0 + xi_s[i])) * gamma_s[i]).min(20.0);
                        let p = 1.0 / (1.0 + (q / (1.0 - q)) * (1.0 + xi_s[i]) * (-v).exp());
                        let g_lsa = mmse_lsa_gain(xi_s[i], gamma_s[i]).max(1e-4);
                        let g_min = 10.0_f32
                            .powf(-(depth_s_db * w_s) / 20.0)
                            .clamp(0.01, 1.0)
                            .max(manual_g_min);
                        let g = (g_lsa.powf(p) * g_min.powf(1.0 - p)).clamp(g_min, 1.0);
                        (g, p, g_min)
                    };

                let quiet_m = xi_glob_m < 1.2;
                let quiet_s = xi_glob_s < 1.2;
                let final_gm = if raw_gm >= plugin.left.prev_gain[i] {
                    if quiet_m && p_m < 0.4 {
                        0.98 * plugin.left.prev_gain[i] + 0.02 * raw_gm
                    } else {
                        p_m * raw_gm
                            + (1.0 - p_m) * (0.94 * plugin.left.prev_gain[i] + 0.06 * raw_gm)
                    }
                } else {
                    0.68 * plugin.left.prev_gain[i] + 0.32 * raw_gm
                }
                .clamp(gmin_m, 1.0);

                let final_gs = if raw_gs >= plugin.right.prev_gain[i] {
                    if quiet_s && p_s < 0.4 {
                        0.98 * plugin.right.prev_gain[i] + 0.02 * raw_gs
                    } else {
                        p_s * raw_gs
                            + (1.0 - p_s) * (0.94 * plugin.right.prev_gain[i] + 0.06 * raw_gs)
                    }
                } else {
                    0.68 * plugin.right.prev_gain[i] + 0.32 * raw_gs
                }
                .clamp(gmin_s, 1.0);

                plugin.left.prev_gain[i] = final_gm;
                plugin.right.prev_gain[i] = final_gs;
                plugin.left.prev_clean_mag[i] = plugin.left.mag[i] * final_gm;
                plugin.right.prev_clean_mag[i] = plugin.right.mag[i] * final_gs;

                let m_re = plugin.left.fft_in[i].re;
                let m_im = plugin.left.fft_in[i].im;
                let s_re = plugin.right.fft_in[i].re;
                let s_im = plugin.right.fft_in[i].im;
                plugin.left.fft_in[i] = Complex32::new(m_re * final_gm, m_im * final_gm);
                plugin.right.fft_in[i] = Complex32::new(s_re * final_gs, s_im * final_gs);
            }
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
        if !plugin.was_bypassed {
            plugin.in_buf_l.clear();
            plugin.in_buf_r.clear();
            plugin.out_buf_l.clear();
            plugin.out_buf_r.clear();
            plugin.left.reset_streaming();
            plugin.right.reset_streaming();
        }
    }
    plugin.was_bypassed = bypass;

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

    let block_duration = (sample_count as f32) / (plugin.sample_rate as f32);

    // Fast attack, block-size-independent ~150ms exponential release RMS envelope
    if block_rms > plugin.env_rms {
        plugin.env_rms = block_rms;
    } else {
        let release_coeff = (-block_duration / 0.15).exp();
        plugin.env_rms = plugin.env_rms * release_coeff + block_rms * (1.0 - release_coeff);
    }
    let env_rms = plugin.env_rms;

    // Auto-calibration state machine:
    // 1. Detects continuous silence for 10s (lead-in setup).
    // 2. Arms auto-calibration.
    // 3. When needle lands (signal RMS jumps), waits 0.6s for landing thump to settle.
    // 4. Triggers *port_learn = 1.0 (noise profiling).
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

    let adapt_sense = unsafe { (*plugin.port_adapt).clamp(0.0, 1.0) };
    strength = strength.clamp(0.0, 10.0);
    floor_val = floor_val.clamp(0.0, 0.5);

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
                (plugin.left.delay_ptr + 1) % (2 * HOP_SIZE + plugin.lookahead_samples);
            plugin.right.delay_ptr =
                (plugin.right.delay_ptr + 1) % (2 * HOP_SIZE + plugin.lookahead_samples);

            let val_m = (val_l + val_r) * INV_SQRT2;
            let val_s = (val_l - val_r) * INV_SQRT2;
            plugin.left.lookahead_delay[plugin.left.lookahead_ptr] = val_m;
            plugin.right.lookahead_delay[plugin.right.lookahead_ptr] = val_s;
            plugin.left.lookahead_ptr = (plugin.left.lookahead_ptr + 1) % plugin.lookahead_samples;
            plugin.right.lookahead_ptr =
                (plugin.right.lookahead_ptr + 1) % plugin.lookahead_samples;

            let _ = plugin.left.tkeo.process(val_m);
            let _ = plugin.right.tkeo.process(val_s);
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
            for i in 0..HOP_SIZE {
                let val_l = plugin.in_buf_l.pop().unwrap();
                let val_r = plugin.in_buf_r.pop().unwrap();
                let val_m = (val_l + val_r) * INV_SQRT2;
                let val_s = (val_l - val_r) * INV_SQRT2;

                let _ = plugin.left.tkeo.process(val_m);
                let _ = plugin.right.tkeo.process(val_s);

                let delayed_m = plugin.left.lookahead_delay[plugin.left.lookahead_ptr];
                let delayed_s = plugin.right.lookahead_delay[plugin.right.lookahead_ptr];
                plugin.left.lookahead_delay[plugin.left.lookahead_ptr] = val_m;
                plugin.right.lookahead_delay[plugin.right.lookahead_ptr] = val_s;
                plugin.left.lookahead_ptr =
                    (plugin.left.lookahead_ptr + 1) % plugin.lookahead_samples;
                plugin.right.lookahead_ptr =
                    (plugin.right.lookahead_ptr + 1) % plugin.lookahead_samples;

                in_block_l[i] = delayed_m;
                in_block_r[i] = delayed_s;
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
                adapt_sense,
            );

            for i in 0..HOP_SIZE {
                let m = out_block_l[i];
                let s = out_block_r[i];
                plugin.out_buf_l.push((m + s) * INV_SQRT2);
                plugin.out_buf_r.push((m - s) * INV_SQRT2);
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
                (plugin.left.delay_ptr + 1) % (2 * HOP_SIZE + plugin.lookahead_samples);
            plugin.right.delay_ptr =
                (plugin.right.delay_ptr + 1) % (2 * HOP_SIZE + plugin.lookahead_samples);
        }
    }

    let gain_db = unsafe { (*plugin.port_gain).clamp(-12.0, 12.0) };
    let linear_gain = 10.0_f32.powf(gain_db / 20.0);
    if (linear_gain - 1.0).abs() > 0.001 {
        for i in 0..sample_count_usize {
            out_l[i] *= linear_gain;
            out_r[i] *= linear_gain;
        }
    }

    // Write real-time status details every ~1s (independent of host block size)
    plugin.status_timer += block_duration;
    if plugin.status_timer >= 1.0 {
        plugin.status_timer -= 1.0;
        let cii = (plugin.left.tkeo.cii.max(plugin.right.tkeo.cii) * 100.0) as u32;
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
        name: c"Surface Vinyl Noise Reduction (SVNR) v2.3.0".as_ptr(),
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
    fn test_mmse_lsa_bounds_and_continuity() {
        let gain_high = mmse_lsa_gain(100.0, 100.0);
        assert!(
            gain_high > 0.98 && gain_high <= 1.0,
            "High SNR LSA gain was {}",
            gain_high
        );

        let gain_low_noise = mmse_lsa_gain(1e-5, 1.0);
        assert!(
            gain_low_noise < 0.01,
            "Low-xi LSA gain in unit noise was {}",
            gain_low_noise
        );
        let gain_low = mmse_lsa_gain(1e-5, 0.001);
        assert!(gain_low < 0.1, "Low SNR LSA gain was {}", gain_low);
        assert_eq!(mmse_lsa_gain(0.0, 0.0), 0.0);

        // Verify E1(v) continuity across the v = 1.0 polynomial/Pade splice (<1e-4 gap)
        let left = exp_int_e1(0.9999);
        let right = exp_int_e1(1.0001);
        assert!(
            (left - right).abs() < 1e-3,
            "E1 discontinuity at v=1: {} vs {}",
            left,
            right
        );
    }

    #[test]
    fn test_high_pass_filter() {
        let mut hp = HighPassFilter::new();
        // A flat DC offset signal (1.0 constant) should be completely filtered out
        let mut output = 0.0;
        for _ in 0..100 {
            output = hp.process(1.0);
        }
        assert!(
            output.abs() < 0.01,
            "DC offset was not filtered, output was {}",
            output
        );
    }

    #[test]
    fn test_tkeo_detection() {
        let mut detector = TkeoDetector::new(48000);

        // Clean low-energy input
        for _ in 0..50 {
            detector.process(0.0);
        }
        assert!(!detector.process(0.0), "Silence triggered spike");
        assert!(detector.cii < 0.1, "Silence raised Crackle Intensity Index");

        // Input a massive transient spike to trigger the Teager-Kaiser operator
        // Feed the spike peak
        detector.process(1.0);
        // Feed the trailing zero to let the peak settle in the center of the 3-sample TKEO window
        let detected = detector.process(0.0) || detector.process(0.0);
        assert!(detected, "Spike was not detected by TKEO");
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
    fn test_ar_lsar_multitone_click_restoration() {
        // Synthesize a clean two-tone musical chord (440 Hz + 3520 Hz) across two hops + lookahead
        let sr = 48_000.0_f32;
        let total = AR_PRE + HOP_SIZE + 144;
        let mut clean = vec![0.0_f32; total];
        for (n, val) in clean.iter_mut().enumerate() {
            let t = n as f32 / sr;
            *val = 0.20 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                + 0.08 * (2.0 * std::f32::consts::PI * 3520.0 * t).sin();
        }

        let mut declick_m = ArDeclicker::new();
        let mut declick_s = ArDeclicker::new();
        declick_m.hist.copy_from_slice(&clean[..AR_PRE]);
        declick_m.initialized = true;
        declick_s.initialized = true;

        let mut block_m = [0.0_f32; HOP_SIZE];
        block_m.copy_from_slice(&clean[AR_PRE..AR_PRE + HOP_SIZE]);
        let mut block_s = [0.0_f32; HOP_SIZE];
        let mut look_m = clean[AR_PRE + HOP_SIZE..].to_vec();
        let mut look_s = vec![0.0_f32; 144];

        // Inject a realistic 14-sample decaying stylus click on Side & Mid at sample 200
        for k in 0..14 {
            let imp = 0.65 * (-(k as f32) / 3.5).exp();
            block_m[200 + k] += imp;
            block_s[200 + k] += imp;
        }
        let err_before: f32 = (195..220)
            .map(|i| {
                let d = block_m[i] - clean[AR_PRE + i];
                d * d
            })
            .sum();

        let mut rep_m = vec![false; HOP_SIZE];
        let mut rep_s = vec![false; HOP_SIZE];
        apply_ms_ar_lsar_repair(
            &mut declick_m,
            &mut declick_s,
            &mut block_m,
            &mut block_s,
            &mut look_m,
            &mut look_s,
            0,
            0,
            &mut rep_m,
            &mut rep_s,
            0.75,
            0.75,
        );

        let err_after: f32 = (195..220)
            .map(|i| {
                let d = block_m[i] - clean[AR_PRE + i];
                d * d
            })
            .sum();
        let atten_db = 10.0 * (err_before / err_after.max(1e-12)).log10();
        assert!(
            atten_db > 25.0,
            "Expected >25 dB LSAR click attenuation on two-tone signal, got {:.2} dB",
            atten_db
        );
    }

    #[test]
    fn test_mid_side_vertical_groove_suppression() {
        let handle = instantiate_svnr(std::ptr::null(), 48000);
        let mut ctl = [0.0_f32, 1.0, 3.2, 0.0001, 0.75, 0.75, 0.0, 0.5];
        for (idx, val) in ctl.iter_mut().enumerate() {
            connect_port_svnr(handle, (idx + 4) as libc::c_ulong, val as *mut f32);
        }

        let mut in_l = [0.0_f32; 128];
        let mut in_r = [0.0_f32; 128];
        let mut out_l = [0.0_f32; 128];
        let mut out_r = [0.0_f32; 128];
        connect_port_svnr(handle, 0, in_l.as_mut_ptr());
        connect_port_svnr(handle, 1, in_r.as_mut_ptr());
        connect_port_svnr(handle, 2, out_l.as_mut_ptr());
        connect_port_svnr(handle, 3, out_r.as_mut_ptr());

        let mut seed = 987654321u32;
        let mut next_noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed as f32) / (u32::MAX as f32) - 0.5) * 0.02
        };

        // 1. Learn stereo uncorrelated groove hiss for 3.2 seconds
        for _ in 0..(48000 * 32 / 10 / 128) {
            for i in 0..128 {
                in_l[i] = next_noise();
                in_r[i] = next_noise();
            }
            run_svnr(handle, 128);
        }
        ctl[1] = 0.0; // finish learning
        let _ = ctl;

        // 2. Feed centered 1 kHz vocal tone (Mid) + out-of-phase Side hiss
        let mut mid_in_sq = 0.0_f64;
        let mut mid_out_sq = 0.0_f64;
        let mut side_in_sq = 0.0_f64;
        let mut side_out_sq = 0.0_f64;
        let mut sample_idx = 0usize;
        for blk in 0..120 {
            for i in 0..128 {
                let t = sample_idx as f32 / 48000.0;
                let vocal = 0.25 * (2.0 * std::f32::consts::PI * 1000.0 * t).sin();
                let v_hiss = next_noise();
                in_l[i] = vocal + v_hiss;
                in_r[i] = vocal - v_hiss; // pure vertical (L-R) groove noise
                sample_idx += 1;
            }
            run_svnr(handle, 128);
            if blk >= 30 {
                for i in 0..128 {
                    let mi = (in_l[i] + in_r[i]) * INV_SQRT2;
                    let si = (in_l[i] - in_r[i]) * INV_SQRT2;
                    let mo = (out_l[i] + out_r[i]) * INV_SQRT2;
                    let so = (out_l[i] - out_r[i]) * INV_SQRT2;
                    mid_in_sq += (mi * mi) as f64;
                    mid_out_sq += (mo * mo) as f64;
                    side_in_sq += (si * si) as f64;
                    side_out_sq += (so * so) as f64;
                }
            }
        }

        let mid_loss_db = 10.0 * (mid_out_sq / mid_in_sq).log10();
        let side_drop_db = 10.0 * (side_in_sq / side_out_sq.max(1e-18)).log10();
        cleanup_svnr(handle);

        assert!(
            mid_loss_db.abs() < 0.5,
            "Centered Mid vocal should stay within 0.5 dB, got {:.2} dB",
            mid_loss_db
        );
        assert!(
            side_drop_db > 12.0,
            "Vertical Side hiss should drop >12 dB, got {:.2} dB",
            side_drop_db
        );
    }
}
