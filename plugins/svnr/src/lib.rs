#![allow(
    non_camel_case_types,
    clippy::too_many_arguments,
    clippy::manual_c_str_literals,
    clippy::collapsible_if,
    clippy::manual_range_contains,
    clippy::manual_memcpy,
    clippy::needless_range_loop,
    clippy::manual_clamp,
    clippy::excessive_precision
)]

use rustfft::{FftPlanner, num_complex::Complex32};
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::io::{Read, Write};
use std::slice;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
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
const SVNR_DELTA: usize = 8;
const SVNR_RAW_L: usize = 9;
const SVNR_RAW_R: usize = 10;

const FFT_SIZE: usize = 1024;
const HOP_SIZE: usize = 512;
const BINS: usize = FFT_SIZE / 2 + 1; // 513 frequency bins (DC to Nyquist)

// ============================================================================
// MCRA (Minima Controlled Recursive Averaging) Constants
// At 48kHz and 512-sample hop size, 1 frame ≈ 10.67ms.
// A half-window of 47 frames represents a ~0.5-second observation window.
// ============================================================================
const MCRA_HALF_WINDOW: usize = 47;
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
        let y = self.hp.process(x);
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
        }
    }

    /// Pre-seeds MCRA from a computed static lead-in groove fingerprint
    fn seed_from_profile(&mut self, noise_profile: &[f32]) {
        for i in 0..BINS {
            let power = noise_profile[i] * noise_profile[i];
            self.noise_est[i] = power.max(1e-15);
            self.p_smooth[i] = power.max(1e-15);
            self.min_buf_a[i] = power.max(1e-15);
            self.min_buf_b[i] = power.max(1e-15);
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

        // Apply presence indicator and calculate updated noise power per bin
        for i in 0..BINS {
            let p_min = self.min_buf_a[i].min(self.min_buf_b[i]).max(1e-15);
            let ratio = self.p_smooth[i] / p_min;

            // Indicator: 1.0 represents signal presence, 0.0 represents noise only
            let presence = if ratio > MCRA_DELTA { 1.0_f32 } else { 0.0_f32 };

            // Dynamic tracking freeze:
            // When presence = 1.0 (music/speech active), alpha_d = MCRA_ALPHA_D_SLOW (1.0).
            // Under alpha_d = 1.0, the noise estimate is frozen (1.0 * noise_est + 0.0 * power),
            // preserving sustained notes. During silence, alpha_d drops to 0.85, updating the noise floor.
            let alpha_d = MCRA_ALPHA_D_SLOW * presence + MCRA_ALPHA_D_FAST * (1.0 - presence);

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
    gain_smooth: Vec<f32>,
    profile_loaded: bool,
    prev_magnitude: Vec<f32>,
    prev_clean_mag: Vec<f32>,
    transient_hold: usize,
    flux_mean: f32,
    delay_line: Vec<f32>,
    delay_ptr: usize,
    lookahead_delay: Vec<f32>,
    lookahead_ptr: usize,
    tkeo: TkeoDetector,
    mcra: McraState,
    fft_in: Vec<Complex32>,
    mag: Vec<f32>,
    raw_delay: Vec<f32>,
    raw_delay_ptr: usize,
}

impl ChannelState {
    fn new(sample_rate: u32, lookahead_samples: usize) -> Self {
        Self {
            input_fifo: vec![0.0; FFT_SIZE * 2],
            output_accum: vec![0.0; FFT_SIZE * 2],
            fifo_fill: 0,
            noise_profile: vec![0.0; BINS],
            gain_smooth: vec![1.0; BINS],
            profile_loaded: false,
            prev_magnitude: vec![0.0; BINS],
            prev_clean_mag: vec![0.0; BINS],
            transient_hold: 0,
            flux_mean: 0.01,
            delay_line: vec![0.0; HOP_SIZE + lookahead_samples],
            delay_ptr: 0,
            lookahead_delay: vec![0.0; lookahead_samples],
            lookahead_ptr: 0,
            tkeo: TkeoDetector::new(sample_rate),
            mcra: McraState::new(),
            fft_in: vec![Complex32::new(0.0, 0.0); FFT_SIZE],
            mag: vec![0.0; BINS],
            raw_delay: vec![0.0; 8192],
            raw_delay_ptr: 0,
        }
    }
}

struct WriteThreadState {
    write_buffer: Vec<f32>,
    write_pending: bool,
    thread_should_exit: bool,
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
    port_delta: *const f32,
    port_raw_l: *const f32,
    port_raw_r: *const f32,

    window: Vec<f32>,
    learn_accum_l: Vec<f32>,
    learn_accum_r: Vec<f32>,
    learn_frame_count: usize,
    is_learning: bool,

    write_state: Arc<(
        Mutex<WriteThreadState>,
        Condvar,
        AtomicU32,
        AtomicBool,
        AtomicBool,
    )>,
    write_thread_handle: Option<thread::JoinHandle<()>>,

    auto_ready: bool,

    delta_align_state: usize,
    align_buf_raw: Vec<f32>,
    align_buf_out: Vec<f32>,
    align_idx: usize,
    delta_total_delay: usize,
    delta_polarity: f32,

    silence_timer: f32,
    signal_timer: f32,
    settle_timer: f32,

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

static PORT_DESCRIPTORS: [LADSPA_PortDescriptor; 11] = [
    LADSPA_PORT_INPUT | LADSPA_PORT_AUDIO,   // L_IN
    LADSPA_PORT_INPUT | LADSPA_PORT_AUDIO,   // R_IN
    LADSPA_PORT_OUTPUT | LADSPA_PORT_AUDIO,  // L_OUT
    LADSPA_PORT_OUTPUT | LADSPA_PORT_AUDIO,  // R_OUT
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // BYPASS
    LADSPA_PORT_INPUT | LADSPA_PORT_OUTPUT | LADSPA_PORT_CONTROL, // LEARN
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // STRENGTH
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // FLOOR
    LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL, // DELTA
    LADSPA_PORT_INPUT | LADSPA_PORT_AUDIO,   // RAW L_IN
    LADSPA_PORT_INPUT | LADSPA_PORT_AUDIO,   // RAW R_IN
];

struct PortNamesWrapper([*const c_char; 11]);
unsafe impl Sync for PortNamesWrapper {}

static PORT_NAMES: PortNamesWrapper = PortNamesWrapper([
    b"Input Left\0".as_ptr() as *const c_char,
    b"Input Right\0".as_ptr() as *const c_char,
    b"Output Left\0".as_ptr() as *const c_char,
    b"Output Right\0".as_ptr() as *const c_char,
    b"Bypass\0".as_ptr() as *const c_char,
    b"Learn Noise\0".as_ptr() as *const c_char,
    b"Strength\0".as_ptr() as *const c_char,
    b"Floor\0".as_ptr() as *const c_char,
    b"Delta Mode\0".as_ptr() as *const c_char,
    b"Raw Input Left\0".as_ptr() as *const c_char,
    b"Raw Input Right\0".as_ptr() as *const c_char,
]);

static PORT_RANGE_HINTS: [LADSPA_PortRangeHint; 11] = [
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
        upper_bound: 1.0,
    },
    LADSPA_PortRangeHint {
        hint_descriptor: LADSPA_HINT_TOGGLED | LADSPA_HINT_DEFAULT_0,
        lower_bound: 0.0,
        upper_bound: 1.0,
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
        hint_descriptor: LADSPA_HINT_TOGGLED | LADSPA_HINT_DEFAULT_0,
        lower_bound: 0.0,
        upper_bound: 1.0,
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
];

extern "C" fn instantiate_svnr(
    _descriptor: *const LADSPA_Descriptor,
    sample_rate: libc::c_ulong,
) -> LADSPA_Handle {
    let lookahead_samples = (0.003 * sample_rate as f32).round() as usize;
    let learn_frames = (3.0 * sample_rate as f32 / HOP_SIZE as f32).round() as usize;

    let mut left = ChannelState::new(sample_rate as u32, lookahead_samples);
    let mut right = ChannelState::new(sample_rate as u32, lookahead_samples);

    // Sine Window setup (satisfies constant-overlap-add constraint perfectly)
    let mut window = vec![0.0; FFT_SIZE];
    for i in 0..FFT_SIZE {
        let w = 0.5 * (1.0 - ((2.0 * std::f32::consts::PI * i as f32) / (FFT_SIZE as f32)).cos());
        window[i] = w.sqrt();
    }

    // Attempt to restore noise fingerprint baseline from XDG config directory
    if let Ok(mut f) = File::open(get_fingerprint_path()) {
        if let Ok(metadata) = f.metadata() {
            if metadata.len() == (BINS * 2 * 4) as u64 {
                let mut temp = vec![0.0; BINS * 2];
                let bytes: &mut [u8] = unsafe {
                    slice::from_raw_parts_mut(temp.as_mut_ptr() as *mut u8, temp.len() * 4)
                };
                if f.read_exact(bytes).is_ok() {
                    left.noise_profile.copy_from_slice(&temp[0..BINS]);
                    right.noise_profile.copy_from_slice(&temp[BINS..BINS * 2]);
                    left.profile_loaded = true;
                    right.profile_loaded = true;
                    left.mcra.seed_from_profile(&left.noise_profile);
                    right.mcra.seed_from_profile(&right.noise_profile);
                    println!("[SVNR] Restored saved noise fingerprint successfully.");
                }
            } else {
                println!("[SVNR] Saved fingerprint size mismatch. Ignoring.");
            }
        }
    }

    // Threading for writing fingerprint files asynchronously to avoid blockages
    let write_state = Arc::new((
        Mutex::new(WriteThreadState {
            write_buffer: vec![0.0; BINS * 2],
            write_pending: false,
            thread_should_exit: false,
        }),
        Condvar::new(),
        AtomicU32::new(0),
        AtomicBool::new(false),
        AtomicBool::new(false),
    ));

    let write_state_clone = Arc::clone(&write_state);
    let write_thread_handle = thread::spawn(move || {
        let (lock, cvar, atomic_cii, atomic_mcra, atomic_learning) = &*write_state_clone;
        let mut last_status_write = Instant::now();
        loop {
            let mut state = lock.lock().unwrap();
            while !state.write_pending && !state.thread_should_exit {
                let now = Instant::now();
                if now.duration_since(last_status_write) >= Duration::from_secs(1) {
                    break;
                }
                let timeout = Duration::from_secs(1) - now.duration_since(last_status_write);
                let (new_state, timeout_res) = cvar.wait_timeout(state, timeout).unwrap();
                state = new_state;
                if timeout_res.timed_out() {
                    break;
                }
            }
            if state.thread_should_exit {
                break;
            }

            let temp_buffer = if state.write_pending {
                state.write_pending = false;
                Some(state.write_buffer.clone())
            } else {
                None
            };
            drop(state);

            if let Some(buf) = &temp_buffer {
                let f_path = get_fingerprint_path();
                if let Ok(mut f) = File::create(&f_path) {
                    let bytes: &[u8] =
                        unsafe { slice::from_raw_parts(buf.as_ptr() as *const u8, buf.len() * 4) };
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
                let cii = atomic_cii.load(Ordering::Relaxed);
                let mcra_active = atomic_mcra.load(Ordering::Relaxed);
                let is_learning = atomic_learning.load(Ordering::Relaxed);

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
        port_delta: std::ptr::null(),
        port_raw_l: std::ptr::null(),
        port_raw_r: std::ptr::null(),
        window,
        learn_accum_l: vec![0.0; BINS],
        learn_accum_r: vec![0.0; BINS],
        learn_frame_count: 0,
        is_learning: false,
        write_state,
        write_thread_handle: Some(write_thread_handle),
        auto_ready: false,
        delta_align_state: 0,
        align_buf_raw: vec![0.0; 8192],
        align_buf_out: vec![0.0; 8192],
        align_idx: 0,
        delta_total_delay: HOP_SIZE, // Default to HOP_SIZE if not aligned yet
        delta_polarity: 1.0,
        silence_timer: 0.0,
        signal_timer: 0.0,
        settle_timer: 0.0,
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

extern "C" fn connect_port_svnr(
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
        SVNR_DELTA => plugin.port_delta = data_location as *const f32,
        SVNR_RAW_L => plugin.port_raw_l = data_location as *const f32,
        SVNR_RAW_R => plugin.port_raw_r = data_location as *const f32,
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
    fft_forward: &Arc<dyn rustfft::Fft<f32>>,
    fft_inverse: &Arc<dyn rustfft::Fft<f32>>,
    input_block_l: &[f32; HOP_SIZE],
    input_block_r: &[f32; HOP_SIZE],
    output_block_l: &mut [f32; HOP_SIZE],
    output_block_r: &mut [f32; HOP_SIZE],
    strength: f32,
    floor_val: f32,
) {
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
                strength_l *= 0.4; // ease off subtraction on transients
            }
            let mut strength_r = strength * corr_factor;
            if plugin.right.transient_hold > 0 {
                strength_r *= 0.4;
            }

            // Frequency Weighting (Treble protection shelf & Sub-bass protection):
            // 2kHz - 8kHz: Primary crackle & click frequency band -> full target subtraction.
            // 8kHz - 12kHz: Upper treble sibilance/hiss -> 0.6x subtraction to prevent muffling.
            // >12kHz: Air band -> 0.15x subtraction to protect extreme highs and retain brightness.
            // <200Hz: Bass band -> 0.3x subtraction to safeguard sub-bass frequencies.
            let freq_hz = (i as f32) * (plugin.sample_rate as f32) / (FFT_SIZE as f32);
            let freq_weight = if freq_hz > 2000.0 && freq_hz < 8000.0 {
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

            // Teager-Kaiser Energy scaling:
            // Scales high-frequency target based on real-time Crackle Intensity Index.
            // When crackles are actively detected, subtraction strength is dynamically boosted.
            let cii_l = plugin.left.tkeo.cii;
            let cii_r = plugin.right.tkeo.cii;
            let high_freq_boost_l = 1.5 + cii_l * 1.0;
            let high_freq_boost_r = 1.5 + cii_r * 1.0;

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

            let alpha_l = (strength_l * 0.1 * band_weight_l * freq_weight).min(1.0);
            let alpha_r = (strength_r * 0.1 * band_weight_r * freq_weight).min(1.0);

            let mut out_l_re = l_real;
            let mut out_l_im = l_imag;
            let mut out_r_re = r_real;
            let mut out_r_im = r_imag;

            if plugin.is_learning {
                plugin.learn_accum_l[i] += l_mag;
                plugin.learn_accum_r[i] += r_mag;
            } else {
                // --- LEFT CHANNEL DSP ---
                let noise_val_l = if plugin.left.mcra.initialized {
                    plugin.left.mcra.noise_magnitude(i)
                } else if plugin.left.profile_loaded {
                    plugin.left.noise_profile[i]
                } else {
                    0.0
                };

                if noise_val_l > 0.0 {
                    let noise_sq_l = noise_val_l * noise_val_l + 1e-10;
                    let signal_sq_l = l_mag * l_mag;
                    let mut gamma_l = signal_sq_l / noise_sq_l;

                    // Noise Masking Threshold: bypass suppression for highly dominant bins
                    let mask_threshold = signal_sq_l * 0.001; // -30dB
                    let effective_noise_sq = if noise_sq_l < mask_threshold {
                        1e-10
                    } else {
                        noise_sq_l
                    };
                    if effective_noise_sq == 1e-10 {
                        gamma_l = 1000.0;
                    }

                    // Decision-Directed a priori SNR estimation (prevents musical noise musical artifacts)
                    let alpha_dd = 0.98;
                    let prev_clean_sq =
                        plugin.left.prev_clean_mag[i] * plugin.left.prev_clean_mag[i];
                    let xi_l = alpha_dd * (prev_clean_sq / noise_sq_l)
                        + (1.0 - alpha_dd) * (gamma_l - 1.0).max(0.0);

                    let em_gain_raw = ephraim_malah_gain(xi_l, gamma_l);
                    let em_gain = (1.0 - (1.0 - em_gain_raw) * alpha_l).clamp(0.0, 1.0);

                    let min_floor_l = noise_val_l * floor_val * 2.0;
                    let clean_mag_l = (l_mag * em_gain).max(min_floor_l).min(l_mag);
                    plugin.left.prev_clean_mag[i] = clean_mag_l;

                    let target_gain_l = clean_mag_l / l_mag.max(1e-6);
                    plugin.left.gain_smooth[i] =
                        0.7 * plugin.left.gain_smooth[i] + 0.3 * target_gain_l;
                    out_l_re *= plugin.left.gain_smooth[i];
                    out_l_im *= plugin.left.gain_smooth[i];
                } else {
                    plugin.left.prev_clean_mag[i] = l_mag;
                }

                // --- RIGHT CHANNEL DSP ---
                let noise_val_r = if plugin.right.mcra.initialized {
                    plugin.right.mcra.noise_magnitude(i)
                } else if plugin.right.profile_loaded {
                    plugin.right.noise_profile[i]
                } else {
                    0.0
                };

                if noise_val_r > 0.0 {
                    let noise_sq_r = noise_val_r * noise_val_r + 1e-10;
                    let signal_sq_r = r_mag * r_mag;
                    let mut gamma_r = signal_sq_r / noise_sq_r;

                    let mask_threshold = signal_sq_r * 0.001; // -30dB
                    let effective_noise_sq = if noise_sq_r < mask_threshold {
                        1e-10
                    } else {
                        noise_sq_r
                    };
                    if effective_noise_sq == 1e-10 {
                        gamma_r = 1000.0;
                    }

                    let alpha_dd = 0.98;
                    let prev_clean_sq =
                        plugin.right.prev_clean_mag[i] * plugin.right.prev_clean_mag[i];
                    let xi_r = alpha_dd * (prev_clean_sq / noise_sq_r)
                        + (1.0 - alpha_dd) * (gamma_r - 1.0).max(0.0);

                    let em_gain_raw = ephraim_malah_gain(xi_r, gamma_r);
                    let em_gain = (1.0 - (1.0 - em_gain_raw) * alpha_r).clamp(0.0, 1.0);

                    let min_floor_r = noise_val_r * floor_val * 2.0;
                    let clean_mag_r = (r_mag * em_gain).max(min_floor_r).min(r_mag);
                    plugin.right.prev_clean_mag[i] = clean_mag_r;

                    let target_gain_r = clean_mag_r / r_mag.max(1e-6);
                    plugin.right.gain_smooth[i] =
                        0.7 * plugin.right.gain_smooth[i] + 0.3 * target_gain_r;
                    out_r_re *= plugin.right.gain_smooth[i];
                    out_r_im *= plugin.right.gain_smooth[i];
                } else {
                    plugin.right.prev_clean_mag[i] = r_mag;
                }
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
        for i in 1..half_fft {
            plugin.left.fft_in[FFT_SIZE - i] = plugin.left.fft_in[i].conj();
            plugin.right.fft_in[FFT_SIZE - i] = plugin.right.fft_in[i].conj();
        }

        // Backward IFFT
        fft_inverse.process(&mut plugin.left.fft_in);
        fft_inverse.process(&mut plugin.right.fft_in);

        // Hanning synthesis window + overlap-add (COLA normalization scale)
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
extern "C" fn run_svnr(instance: LADSPA_Handle, sample_count: libc::c_ulong) {
    let plugin = unsafe { &mut *(instance as *mut SvnrPlugin) };
    let bypass = unsafe { *plugin.port_bypass >= 0.5 };

    if bypass {
        plugin.auto_ready = false;
        plugin.silence_timer = 0.0;
        plugin.signal_timer = 0.0;
        plugin.settle_timer = 0.0;
    }

    // Calculate RMS of incoming block to drive auto-calibration trigger
    let mut rms_sum = 0.0;
    let sample_count = sample_count as usize;
    if sample_count > 0 {
        let in_l = unsafe { slice::from_raw_parts(plugin.port_input_l, sample_count) };
        let in_r = unsafe { slice::from_raw_parts(plugin.port_input_r, sample_count) };
        for i in 0..sample_count {
            rms_sum += (in_l[i] * in_l[i] + in_r[i] * in_r[i]) as f64;
        }
    }
    let block_rms = ((rms_sum / (2.0 * (if sample_count > 0 { sample_count } else { 1 }) as f64))
        as f32)
        .sqrt();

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
                println!("[SVNR] Auto-calibration armed (silence detected).");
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
                        println!("[SVNR] Auto-calibration triggered: learning noise floor.");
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
        plugin.is_learning = true;
        println!("[SVNR] Noise learning active...");
    } else if !learn_signal && plugin.is_learning {
        plugin.is_learning = false;
        println!("[SVNR] Noise learning cancelled.");
    }

    let in_l = unsafe { slice::from_raw_parts(plugin.port_input_l, sample_count) };
    let in_r = unsafe { slice::from_raw_parts(plugin.port_input_r, sample_count) };

    // Fallback safely if raw ports aren't connected yet (Carla might not have wired them up)
    let raw_l = if plugin.port_raw_l.is_null() {
        in_l
    } else {
        unsafe { slice::from_raw_parts(plugin.port_raw_l, sample_count) }
    };
    let raw_r = if plugin.port_raw_r.is_null() {
        in_r
    } else {
        unsafe { slice::from_raw_parts(plugin.port_raw_r, sample_count) }
    };

    let out_l = unsafe { slice::from_raw_parts_mut(plugin.port_output_l, sample_count) };
    let out_r = unsafe { slice::from_raw_parts_mut(plugin.port_output_r, sample_count) };

    let delta_mode = unsafe {
        if plugin.port_delta.is_null() {
            false
        } else {
            *plugin.port_delta >= 0.5
        }
    };

    if bypass {
        for i in 0..sample_count {
            let val_l = in_l[i];
            let val_r = in_r[i];

            let raw_delayed_l = plugin.left.raw_delay[plugin.left.delay_ptr];
            let raw_delayed_r = plugin.right.raw_delay[plugin.right.delay_ptr];

            out_l[i] = plugin.left.delay_line[plugin.left.delay_ptr];
            out_r[i] = plugin.right.delay_line[plugin.right.delay_ptr];

            plugin.left.delay_line[plugin.left.delay_ptr] = val_l;
            plugin.right.delay_line[plugin.right.delay_ptr] = val_r;

            plugin.left.raw_delay[plugin.left.delay_ptr] = raw_l[i];
            plugin.right.raw_delay[plugin.right.delay_ptr] = raw_r[i];

            if delta_mode {
                out_l[i] = raw_delayed_l - out_l[i];
                out_r[i] = raw_delayed_r - out_r[i];
            }

            plugin.left.delay_ptr =
                (plugin.left.delay_ptr + 1) % (HOP_SIZE + plugin.lookahead_samples);
            plugin.right.delay_ptr =
                (plugin.right.delay_ptr + 1) % (HOP_SIZE + plugin.lookahead_samples);

            plugin.left.lookahead_delay[plugin.left.lookahead_ptr] = val_l;
            plugin.right.lookahead_delay[plugin.right.lookahead_ptr] = val_r;
            plugin.left.lookahead_ptr = (plugin.left.lookahead_ptr + 1) % plugin.lookahead_samples;
            plugin.right.lookahead_ptr =
                (plugin.right.lookahead_ptr + 1) % plugin.lookahead_samples;

            let _ = plugin.left.tkeo.process(val_l);
            let _ = plugin.right.tkeo.process(val_r);
        }
    } else {
        // Accumulate raw input into ring buffers
        for i in 0..sample_count {
            plugin.in_buf_l.push(in_l[i]);
            plugin.in_buf_r.push(in_r[i]);
        }

        // Process only when a full HOP_SIZE block is available
        while plugin.in_buf_l.len() >= HOP_SIZE && plugin.in_buf_r.len() >= HOP_SIZE {
            let mut in_block_l = [0.0; HOP_SIZE];
            let mut in_block_r = [0.0; HOP_SIZE];
            let mut transient_detected_l = false;
            let mut transient_detected_r = false;

            for i in 0..HOP_SIZE {
                let val_l = plugin.in_buf_l.pop().unwrap();
                let val_r = plugin.in_buf_r.pop().unwrap();

                if plugin.left.tkeo.process(val_l) {
                    transient_detected_l = true;
                }
                if plugin.right.tkeo.process(val_r) {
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

            let fft_forward = Arc::clone(&plugin.fft_forward);
            let fft_inverse = Arc::clone(&plugin.fft_inverse);
            process_stereo(
                plugin,
                &fft_forward,
                &fft_inverse,
                &in_block_l,
                &in_block_r,
                &mut out_block_l,
                &mut out_block_r,
                strength,
                floor_val,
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

                    // Push noise profile buffer asynchronously to disk writer thread
                    {
                        let (lock, cvar, _, _, _) = &*plugin.write_state;
                        let mut state = lock.lock().unwrap();
                        state.write_buffer[0..BINS].copy_from_slice(&plugin.left.noise_profile);
                        state.write_buffer[BINS..BINS * 2]
                            .copy_from_slice(&plugin.right.noise_profile);
                        state.write_pending = true;
                        cvar.notify_one();
                    }

                    println!("[SVNR] Fingerprint learning completed. Saved to disk.");
                }
            }
        }

        // Emit as many processed samples as the host requested
        let out_count = sample_count
            .min(plugin.out_buf_l.len())
            .min(plugin.out_buf_r.len());
        for i in 0..out_count {
            out_l[i] = plugin.out_buf_l.pop().unwrap();
            out_r[i] = plugin.out_buf_r.pop().unwrap();
        }
        for i in out_count..sample_count {
            out_l[i] = 0.0;
            out_r[i] = 0.0;
        }

        if delta_mode && plugin.delta_align_state == 0 {
            plugin.delta_align_state = 1;
            plugin.align_idx = 0;
        } else if !delta_mode {
            plugin.delta_align_state = 0;
        }

        // Keep bypass delay line fed with dry signal for seamless mode switches
        for i in 0..sample_count {
            let val_l = in_l[i];
            let val_r = in_r[i];

            // 1. Write to raw delay buffer
            plugin.left.raw_delay[plugin.left.raw_delay_ptr] = raw_l[i];
            plugin.right.raw_delay[plugin.right.raw_delay_ptr] = raw_r[i];

            // 2. Read aligned raw sample
            let read_idx_l = (plugin.left.raw_delay_ptr + 8192 - plugin.delta_total_delay) % 8192;
            let read_idx_r = (plugin.right.raw_delay_ptr + 8192 - plugin.delta_total_delay) % 8192;
            let raw_delayed_l = plugin.left.raw_delay[read_idx_l];
            let raw_delayed_r = plugin.right.raw_delay[read_idx_r];

            // 3. Bypass delay line (legacy, used for bypass mode)
            plugin.left.delay_line[plugin.left.delay_ptr] = val_l;
            plugin.right.delay_line[plugin.right.delay_ptr] = val_r;

            // 4. Auto-align delta mode
            if plugin.delta_align_state == 1 {
                if plugin.align_idx < 8192 {
                    plugin.align_buf_raw[plugin.align_idx] = raw_l[i];
                    plugin.align_buf_out[plugin.align_idx] = out_l[i];
                    plugin.align_idx += 1;
                } else {
                    // Compute cross correlation
                    let mut best_d = plugin.delta_total_delay;
                    let mut max_corr_abs = 0.0;
                    let mut best_corr = 0.0;
                    let out_slice = &plugin.align_buf_out[4096..5120]; // 1024 samples
                    
                    let mut energy = 0.0;
                    for x in out_slice { energy += x * x; }
                    
                    if energy > 1e-5 {
                        for d in 0..2048 {
                            let mut corr = 0.0;
                            for j in 0..1024 {
                                corr += out_slice[j] * plugin.align_buf_raw[4096 + j - d];
                            }
                            if corr.abs() > max_corr_abs {
                                max_corr_abs = corr.abs();
                                best_corr = corr;
                                best_d = d;
                            }
                        }
                        plugin.delta_total_delay = best_d;
                        plugin.delta_polarity = if best_corr < 0.0 { -1.0 } else { 1.0 };
                        plugin.delta_align_state = 2; // Aligned
                        println!("[SVNR] Delta mode auto-aligned with latency offset: {} samples, polarity: {}", best_d, plugin.delta_polarity);
                    } else {
                        // Not enough energy to align, try again
                        plugin.align_idx = 0;
                    }
                }
            }

            if delta_mode {
                if plugin.delta_align_state == 2 {
                    out_l[i] = raw_delayed_l - (out_l[i] * plugin.delta_polarity);
                    out_r[i] = raw_delayed_r - (out_r[i] * plugin.delta_polarity);
                }
            }

            plugin.left.delay_ptr = (plugin.left.delay_ptr + 1) % (HOP_SIZE + plugin.lookahead_samples);
            plugin.right.delay_ptr = (plugin.right.delay_ptr + 1) % (HOP_SIZE + plugin.lookahead_samples);
            plugin.left.raw_delay_ptr = (plugin.left.raw_delay_ptr + 1) % 8192;
            plugin.right.raw_delay_ptr = (plugin.right.raw_delay_ptr + 1) % 8192;
        }
    }

    // Write real-time status details every ~1s
    plugin.status_write_counter += 1;
    let frames_per_sec = (plugin.sample_rate as f32 / HOP_SIZE as f32).round() as usize;
    if plugin.status_write_counter >= frames_per_sec {
        plugin.status_write_counter = 0;
        let cii = ((plugin.left.tkeo.cii + plugin.right.tkeo.cii) * 0.5 * 100.0).round() as u32;
        let mcra_active = plugin.left.mcra.initialized && plugin.right.mcra.initialized;
        let is_learning = plugin.is_learning;
        let (_, _, atomic_cii, atomic_mcra, atomic_learning) = &*plugin.write_state;
        atomic_cii.store(cii, Ordering::Relaxed);
        atomic_mcra.store(mcra_active, Ordering::Relaxed);
        atomic_learning.store(is_learning, Ordering::Relaxed);
    }
}

extern "C" fn cleanup_svnr(instance: LADSPA_Handle) {
    if instance.is_null() {
        return;
    }
    let mut plugin = unsafe { Box::from_raw(instance as *mut SvnrPlugin) };

    // Shutdown file writer thread cleanly
    {
        let (lock, cvar, _, _, _) = &*plugin.write_state;
        let mut state = lock.lock().unwrap();
        state.thread_should_exit = true;
        cvar.notify_one();
    }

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
        label: b"svnr\0".as_ptr() as *const c_char,
        properties: LADSPA_PROPERTY_REALTIME,
        name: b"Surface Vinyl Noise Reduction (SVNR)\0".as_ptr() as *const c_char,
        maker: b"Groove DSP Team\0".as_ptr() as *const c_char,
        copyright: b"Copyright (c) 2026, GPLv3\0".as_ptr() as *const c_char,
        port_count: 11,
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
        assert!(
            (magnitude - 0.05).abs() < 1e-5,
            "Seeded MCRA magnitude was {}",
            magnitude
        );
    }
}
