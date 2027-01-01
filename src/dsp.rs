use crate::config::Config;
use crate::profile::{
    compute_features_from_spectrum, db_to_linear, detect_pitch_with_scratch, frame_rms,
    linear_to_db, VoiceProfile, FEATURE_BINS,
};
use crate::ml::{build_features, MlOutput, MlRuntime, VadRuntime, ML_INPUTS, ML_MASK_BANDS};
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;
use std::time::Instant;

/// Log-spaced bands used by the per-band adaptive noise floor.
pub const NOISE_BANDS: usize = 24;
/// Preallocated scratch for the allocation-free autocorrelation pitch detector.
/// Covers frames up to 4096 samples and sample rates up to 192 kHz.
const PITCH_SCRATCH: usize = 8192;
/// Capacity of the minimum-statistics RMS window (~1.5 s at 48 kHz / hop 256).
const RMS_WINDOW_CAP: usize = 1500;

/// Hermite smoothstep between two edges (0 below `e0`, 1 above `e1`).
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Telemetry snapshot for the learned adaptive noise floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseSnapshot {
    pub learned_bands: usize,
    pub mean_gate: f32,
    pub noise_ema_dbfs: f32,
}

/// Per-frame processing state. Owns FFT buffers and smoothing state.
pub struct Processor {
    pub config: Config,
    pub profile: VoiceProfile,

    // FFT
    fft: Arc<dyn RealToComplex<f32>>,
    ifft: Arc<dyn ComplexToReal<f32>>,
    fft_len: usize,
    window: Vec<f32>,
    /// Sum of squared Hann windows across the overlap-add period (~1.5 for 4x overlap).
    cola_norm: f32,
    inbuf: Vec<f32>,
    spectrum: Vec<rustfft::num_complex::Complex32>,
    mags: Vec<f32>,
    time_out: Vec<f32>,

    // Overlap-add
    ola: Vec<f32>,
    hop: usize,

    // Smoothing
    smoothed_gain: f32, // linear gain applied to the voice band mask
    agc_gain: f32,      // linear auto-level gain
    noise_ema: f32,
    voice_prob_smooth: f32,

    // Transient suppression (spectral flux)
    prev_mags: Vec<f32>,
    transient_gain: f32,
    pub last_spectral_flux: f32,
    pub last_transient_gain: f32,

    // True-peak limiter state
    limiter_req: Vec<f32>,
    true_peak_gain: f32,
    limiter_prev1: f32,
    limiter_prev2: f32,
    pub last_true_peak_gain: f32,

    // Per-band adaptive noise floor
    bin_band: Vec<u8>,
    band_rate: u32,
    noise_bands: [f32; NOISE_BANDS],
    band_energy: [f32; NOISE_BANDS],
    band_gate: [f32; NOISE_BANDS],

    // Allocation-free pitch scratch
    pitch_buf: Vec<f32>,
    pitch_corr: Vec<f32>,

    // Feature buffer
    features: Vec<f32>,

    // Optional neural isolation + neural VAD (preallocated, allocation-free)
    ml: Option<MlRuntime>,
    neural_vad: Option<VadRuntime>,
    pub ml_input: [f32; ML_INPUTS],
    ml_output: MlOutput,
    ml_band_gain: [f32; NOISE_BANDS],
    pub last_ml_prob: f32,
    pub last_neural_vad: f32,

    // Profile (v3) per-band spectral isolation mask (preallocated, 64 bands)
    profile_bin_band: Vec<u8>,
    profile_gain: [f32; FEATURE_BINS],
    band_likeness: [f32; FEATURE_BINS],
    pub last_profile_score: f32,
    /// Spectral component of the last profile score (before the pitch gate).
    pub last_profile_spectral: f32,
    pub last_isolation_gain: f32,
    pub last_profile_gain: f32,
    /// VAD (0..1), effective noise estimate (dBFS) and frame noise gate (0..1).
    pub last_vad: f32,
    pub last_noise_dbfs: f32,
    pub last_noise_gate: f32,
    /// Last detected pitch and frames held through short unvoiced gaps.
    pitch_hold: Option<f32>,
    pitch_hold_frames: u32,
    /// Last pitch that was inside the enrolled range. Held briefly so a
    /// competing voice (TV) that wins the pitch detector for a few frames
    /// does not make the user's own speech look out of range.
    pitch_user_hold: Option<f32>,
    pitch_user_hold_frames: u32,
    /// Minimum-statistics window of recent frame RMS values (~1.5 s). The
    /// quietest frames in the window estimate the background level, so pauses
    /// set the floor and loud speech never drags it upward.
    rms_window: Vec<f32>,
    rms_cursor: usize,
    rms_filled: usize,

    // Recent frame capture for live labeling
    last_frame_features: Vec<f32>,
    last_frame_pitch: Option<f32>,
    last_frame_voiced: bool,

    // Metrics
    pub last_voice_prob: f32,
    pub last_rms_dbfs: f32,
    pub last_pitch: Option<f32>,
    pub last_output_gain: f32,
    pub last_peak: f32,
    pub frames_processed: u64,
    pub avg_processing_us: f32,
}

impl Processor {
    pub fn new(mut config: Config, profile: VoiceProfile) -> Self {
        config.sanitize();
        let fft_len = config.fft_len;
        let hop = config.hop;
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_len);
        let ifft = planner.plan_fft_inverse(fft_len);
        let spectrum = fft.make_output_vec();
        let inbuf = fft.make_input_vec();
        let time_out = ifft.make_output_vec();
        let window = hann_window(fft_len);
        let overlaps = fft_len / hop;
        let mut cola_sum = 0.0f32;
        for i in 0..fft_len {
            for k in 0..overlaps {
                let w = window[(i + k * hop) % fft_len];
                cola_sum += w * w;
            }
        }
        let cola_norm = cola_sum / fft_len as f32;
        let mags = vec![0.0f32; spectrum.len()];
        let bin_band = vec![0u8; spectrum.len()];
        let profile_bin_band = vec![0u8; spectrum.len()];
        let spectrum_len = spectrum.len();
        let mut proc = Self {
            config,
            profile,
            fft,
            ifft,
            fft_len,
            window,
            cola_norm,
            inbuf,
            spectrum,
            mags,
            time_out,
            ola: vec![0.0f32; fft_len],
            hop,
            smoothed_gain: 0.0,
            agc_gain: 1.0,
            noise_ema: db_to_linear(-60.0),
            voice_prob_smooth: 0.0,
            prev_mags: vec![0.0f32; spectrum_len],
            transient_gain: 1.0,
            last_spectral_flux: 0.0,
            last_transient_gain: 1.0,
            limiter_req: vec![1.0f32; hop.max(1)],
            true_peak_gain: 1.0,
            limiter_prev1: 0.0,
            limiter_prev2: 0.0,
            last_true_peak_gain: 1.0,
            bin_band,
            band_rate: 0,
            noise_bands: [0.0; NOISE_BANDS],
            band_energy: [0.0; NOISE_BANDS],
            band_gate: [1.0; NOISE_BANDS],
            pitch_buf: vec![0.0f32; PITCH_SCRATCH],
            pitch_corr: vec![0.0f32; PITCH_SCRATCH],
            features: vec![0.0f32; FEATURE_BINS],
            ml: None,
            neural_vad: None,
            ml_input: [0.0; ML_INPUTS],
            ml_output: MlOutput { mask: [1.0; ML_MASK_BANDS], voice_prob: 0.0 },
            ml_band_gain: [1.0; NOISE_BANDS],
            last_ml_prob: 0.0,
            last_neural_vad: 0.0,
            profile_bin_band,
            profile_gain: [1.0; FEATURE_BINS],
            band_likeness: [1.0; FEATURE_BINS],
            last_profile_score: 0.0,
            last_profile_spectral: 0.0,
            last_isolation_gain: 1.0,
            last_profile_gain: 1.0,
            last_vad: 0.0,
            last_noise_dbfs: -60.0,
            last_noise_gate: 1.0,
            pitch_hold: None,
            pitch_hold_frames: 0,
            pitch_user_hold: None,
            pitch_user_hold_frames: 0,
            rms_window: vec![0.0f32; RMS_WINDOW_CAP],
            rms_cursor: 0,
            rms_filled: 0,
            last_frame_features: vec![0.0f32; FEATURE_BINS],
            last_frame_pitch: None,
            last_frame_voiced: false,
            last_voice_prob: 0.0,
            last_rms_dbfs: -90.0,
            last_pitch: None,
            last_output_gain: 0.0,
            last_peak: 0.0,
            frames_processed: 0,
            avg_processing_us: 0.0,
        };
        proc.reload_models();
        proc
    }

    /// Load or unload optional neural models according to the current config.
    /// Any model error is logged by the runtime and leaves the DSP path active.
    fn reload_models(&mut self) {
        let want_ml = self.config.ml_enabled && cfg!(feature = "ml");
        let want_vad = self.config.neural_vad && cfg!(feature = "ml");
        let ml_needed = want_ml;
        if ml_needed {
            let path = self.config.ml_model.as_deref();
            let match_existing = self.ml.as_ref().is_some_and(|m| m.active() && m.source() == path.unwrap_or("built-in"));
            if !match_existing {
                let rt = MlRuntime::speaker(path);
                if rt.active() {
                    eprintln!("[Microphone Utilities] neural isolation model loaded ({})", rt.source());
                    self.ml = Some(rt);
                } else {
                    self.ml = None;
                }
            }
        } else {
            self.ml = None;
        }
        if want_vad {
            let path = self.config.vad_model.as_deref();
            let match_existing = self
                .neural_vad
                .as_ref()
                .is_some_and(|v| v.active() && v.source() == path.unwrap_or("built-in"));
            if !match_existing {
                let rt = VadRuntime::new(path);
                if rt.active() {
                    eprintln!("[Microphone Utilities] neural VAD model loaded ({})", rt.source());
                    self.neural_vad = Some(rt);
                } else {
                    self.neural_vad = None;
                }
            }
        } else {
            self.neural_vad = None;
        }
    }

    pub fn ml_active(&self) -> bool {
        self.ml.as_ref().is_some_and(|m| m.active())
    }

    pub fn neural_vad_active(&self) -> bool {
        self.neural_vad.as_ref().is_some_and(|v| v.active())
    }

    pub fn hop(&self) -> usize {
        self.hop
    }

    pub fn fft_len(&self) -> usize {
        self.fft_len
    }

    /// Clear stream/OLA/smoothing/limiter state for a freshly (re)opened audio
    /// stream without discarding the learned adaptive noise floor or profile.
    pub fn reset_stream_state(&mut self) {
        let (bands, noise_ema_dbfs) = self.export_noise_state();
        self.reset();
        self.import_noise_state(&bands, noise_ema_dbfs);
    }

    /// Update the live config, rebuilding FFT plans/buffers when the frame
    /// geometry (`fft_len`/`hop`) changes. Preserves the voice profile, learned
    /// noise floor and cumulative metrics; resets stream-only DSP state.
    pub fn reconfigure(&mut self, mut config: Config) {
        config.sanitize();
        let geometry_changed = config.fft_len != self.fft_len || config.hop != self.hop;
        self.config = config;
        if !geometry_changed {
            self.reload_models();
            return;
        }
        let fft_len = self.config.fft_len;
        let hop = self.config.hop;
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_len);
        let ifft = planner.plan_fft_inverse(fft_len);
        let spectrum = fft.make_output_vec();
        let inbuf = fft.make_input_vec();
        let time_out = ifft.make_output_vec();
        let window = hann_window(fft_len);
        let overlaps = fft_len / hop;
        let mut cola_sum = 0.0f32;
        for i in 0..fft_len {
            for k in 0..overlaps {
                let w = window[(i + k * hop) % fft_len];
                cola_sum += w * w;
            }
        }
        let cola_norm = cola_sum / fft_len as f32;
        let mags = vec![0.0f32; spectrum.len()];
        let bin_band = vec![0u8; spectrum.len()];
        self.fft = fft;
        self.ifft = ifft;
        self.fft_len = fft_len;
        self.hop = hop;
        self.window = window;
        self.cola_norm = cola_norm;
        self.inbuf = inbuf;
        self.spectrum = spectrum;
        self.mags = mags;
        self.time_out = time_out;
        self.ola = vec![0.0f32; fft_len];
        self.prev_mags = vec![0.0f32; self.mags.len()];
        self.limiter_req = vec![1.0f32; hop.max(1)];
        self.bin_band = bin_band;
        self.profile_bin_band = vec![0u8; self.mags.len()];
        self.band_rate = 0;
        let (bands, noise_ema_dbfs) = self.export_noise_state();
        self.reset();
        self.import_noise_state(&bands, noise_ema_dbfs);
        self.reload_models();
    }

    /// Offline pre-roll helper: run one zero-padded boundary frame through the
    /// synthesis path (overlap-add + limiter) so the first kept output samples
    /// are fully reconstructed, then restore all adaptive analysis state (noise
    /// floor, RMS window, band gates, smoothing, pitch hold, profile/ML gains,
    /// frame counters). The real audio is therefore analyzed as if it started
    /// at the first kept sample. Not for the live audio thread (clones small
    /// buffers for the snapshot; offline processing only).
    pub fn process_frame_preroll(
        &mut self,
        input: &[f32],
        sample_rate: u32,
        out_hop: &mut [f32],
    ) {
        let smoothed_gain = self.smoothed_gain;
        let agc_gain = self.agc_gain;
        let noise_ema = self.noise_ema;
        let voice_prob_smooth = self.voice_prob_smooth;
        let prev_mags = self.prev_mags.clone();
        let transient_gain = self.transient_gain;
        let last_spectral_flux = self.last_spectral_flux;
        let last_transient_gain = self.last_transient_gain;
        let noise_bands = self.noise_bands;
        let band_energy = self.band_energy;
        let band_gate = self.band_gate;
        let pitch_hold = self.pitch_hold;
        let pitch_hold_frames = self.pitch_hold_frames;
        let pitch_user_hold = self.pitch_user_hold;
        let pitch_user_hold_frames = self.pitch_user_hold_frames;
        let rms_window = self.rms_window.clone();
        let rms_cursor = self.rms_cursor;
        let rms_filled = self.rms_filled;
        let ml_input = self.ml_input;
        let ml_output = self.ml_output.clone();
        let ml_band_gain = self.ml_band_gain;
        let last_ml_prob = self.last_ml_prob;
        let last_neural_vad = self.last_neural_vad;
        let profile_gain = self.profile_gain;
        let band_likeness = self.band_likeness;
        let last_profile_score = self.last_profile_score;
        let last_profile_spectral = self.last_profile_spectral;
        let last_isolation_gain = self.last_isolation_gain;
        let last_profile_gain = self.last_profile_gain;
        let last_vad = self.last_vad;
        let last_noise_dbfs = self.last_noise_dbfs;
        let last_noise_gate = self.last_noise_gate;
        let last_voice_prob = self.last_voice_prob;
        let last_rms_dbfs = self.last_rms_dbfs;
        let last_pitch = self.last_pitch;
        let last_output_gain = self.last_output_gain;
        let last_peak = self.last_peak;
        let frames_processed = self.frames_processed;
        let avg_processing_us = self.avg_processing_us;
        let last_frame_features = self.last_frame_features.clone();
        let last_frame_pitch = self.last_frame_pitch;
        let last_frame_voiced = self.last_frame_voiced;

        self.process_frame(input, sample_rate, out_hop);

        // Keep overlap-add and limiter state; restore analysis/learning state.
        self.smoothed_gain = smoothed_gain;
        self.agc_gain = agc_gain;
        self.noise_ema = noise_ema;
        self.voice_prob_smooth = voice_prob_smooth;
        self.prev_mags = prev_mags;
        self.transient_gain = transient_gain;
        self.last_spectral_flux = last_spectral_flux;
        self.last_transient_gain = last_transient_gain;
        self.noise_bands = noise_bands;
        self.band_energy = band_energy;
        self.band_gate = band_gate;
        self.pitch_hold = pitch_hold;
        self.pitch_hold_frames = pitch_hold_frames;
        self.pitch_user_hold = pitch_user_hold;
        self.pitch_user_hold_frames = pitch_user_hold_frames;
        self.rms_window = rms_window;
        self.rms_cursor = rms_cursor;
        self.rms_filled = rms_filled;
        self.ml_input = ml_input;
        self.ml_output = ml_output;
        self.ml_band_gain = ml_band_gain;
        self.last_ml_prob = last_ml_prob;
        self.last_neural_vad = last_neural_vad;
        self.profile_gain = profile_gain;
        self.band_likeness = band_likeness;
        self.last_profile_score = last_profile_score;
        self.last_profile_spectral = last_profile_spectral;
        self.last_isolation_gain = last_isolation_gain;
        self.last_profile_gain = last_profile_gain;
        self.last_vad = last_vad;
        self.last_noise_dbfs = last_noise_dbfs;
        self.last_noise_gate = last_noise_gate;
        self.last_voice_prob = last_voice_prob;
        self.last_rms_dbfs = last_rms_dbfs;
        self.last_pitch = last_pitch;
        self.last_output_gain = last_output_gain;
        self.last_peak = last_peak;
        self.frames_processed = frames_processed;
        self.avg_processing_us = avg_processing_us;
        self.last_frame_features = last_frame_features;
        self.last_frame_pitch = last_frame_pitch;
        self.last_frame_voiced = last_frame_voiced;
    }

    /// Clear overlap-add and smoothing state (e.g. after toggling bypass) to avoid
    /// releasing a stale buffered tail when processing resumes.
    pub fn reset(&mut self) {
        self.ola.fill(0.0);
        self.smoothed_gain = 0.0;
        self.agc_gain = 1.0;
        self.noise_ema = db_to_linear(-60.0);
        self.voice_prob_smooth = 0.0;
        self.noise_bands.fill(0.0);
        self.band_gate.fill(1.0);
        self.ml_band_gain.fill(1.0);
        self.ml_output.mask.fill(1.0);
        self.ml_output.voice_prob = 0.0;
        self.last_ml_prob = 0.0;
        self.last_neural_vad = 0.0;
        self.prev_mags.fill(0.0);
        self.transient_gain = 1.0;
        self.last_spectral_flux = 0.0;
        self.last_transient_gain = 1.0;
        self.profile_gain.fill(1.0);
        self.band_likeness.fill(1.0);
        self.last_profile_score = 0.0;
        self.last_profile_spectral = 0.0;
        self.last_isolation_gain = 1.0;
        self.last_profile_gain = 1.0;
        self.last_vad = 0.0;
        self.last_noise_dbfs = -60.0;
        self.last_noise_gate = 1.0;
        self.pitch_hold = None;
        self.pitch_hold_frames = 0;
        self.pitch_user_hold = None;
        self.pitch_user_hold_frames = 0;
        self.rms_window.fill(0.0);
        self.rms_cursor = 0;
        self.rms_filled = 0;
        self.limiter_req.fill(1.0);
        self.true_peak_gain = 1.0;
        self.limiter_prev1 = 0.0;
        self.limiter_prev2 = 0.0;
        self.last_true_peak_gain = 1.0;
        self.last_voice_prob = 0.0;
        self.last_rms_dbfs = -90.0;
        self.last_output_gain = 0.0;
        self.last_peak = 0.0;
        self.last_pitch = None;
        self.last_frame_voiced = false;
    }

    /// Forget the learned per-band adaptive noise floor and open all band gates,
    /// without disturbing stream smoothing/OLA state. Exposed as IPC `noise-reset`.
    pub fn reset_noise_floor(&mut self) {
        self.noise_bands.fill(0.0);
        self.band_gate.fill(1.0);
        self.noise_ema = db_to_linear(-60.0);
        self.rms_window.fill(0.0);
        self.rms_cursor = 0;
        self.rms_filled = 0;
    }

    /// Current adaptive noise floor state for IPC `noise-status` and debugging.
    pub fn noise_snapshot(&self) -> NoiseSnapshot {
        let learned_bands = self.noise_bands.iter().filter(|&&v| v > 1e-12).count();
        let mean_gate = self.band_gate.iter().sum::<f32>() / NOISE_BANDS as f32;
        NoiseSnapshot {
            learned_bands,
            mean_gate,
            noise_ema_dbfs: linear_to_db(self.noise_ema),
        }
    }

    /// Export the learned per-band noise state for persistence/restoration.
    /// Returns `(bands, broadband_noise_ema_dbfs)`.
    pub fn export_noise_state(&self) -> ([f32; NOISE_BANDS], f32) {
        (self.noise_bands, linear_to_db(self.noise_ema))
    }

    /// Restore a previously exported noise-floor snapshot. Band gates start open
    /// and re-converge on subsequent frames; other stream/OLA state is untouched.
    pub fn import_noise_state(&mut self, bands: &[f32], noise_ema_dbfs: f32) {
        self.noise_bands.fill(0.0);
        for (dst, &src) in self.noise_bands.iter_mut().zip(bands.iter()) {
            if src.is_finite() && src >= 0.0 {
                *dst = src;
            }
        }
        let db = if noise_ema_dbfs.is_finite() {
            noise_ema_dbfs.clamp(-120.0, 0.0)
        } else {
            -60.0
        };
        self.noise_ema = db_to_linear(db);
        self.band_gate.fill(1.0);
    }

    /// Process a mono input frame (length fft_len) and write fft_len samples into `out`,
    /// overlap-adding into the internal OLA buffer. Caller should drain `hop` samples per call.
    /// Returns the number of samples produced (always hop).
    pub fn process_frame(&mut self, input: &[f32], sample_rate: u32, out_hop: &mut [f32]) {
        let started = Instant::now();
        let n = self.fft_len.min(input.len());
        // Windowed copy. Non-finite float samples from a device or a hand-made
        // WAV are treated as silence so they cannot poison the FFT/OLA state.
        let mut any_nonfinite = false;
        for i in 0..self.fft_len {
            let s = if i < n {
                let v = input[i];
                if v.is_finite() {
                    v
                } else {
                    any_nonfinite = true;
                    0.0
                }
            } else {
                0.0
            };
            self.inbuf[i] = s * self.window[i];
        }
        // True (unwindowed) frame RMS for VAD/AGC/telemetry; the Hann window
        // would otherwise under-report loudness by ~3 dB.
        let rms = if any_nonfinite {
            sanitized_rms(&input[..n])
        } else {
            frame_rms(&input[..n])
        };
        self.last_rms_dbfs = linear_to_db(rms);

        // Forward FFT
        if self.fft.process(&mut self.inbuf, &mut self.spectrum).is_err() {
            out_hop.fill(0.0);
            return;
        }

        // Magnitudes
        for (m, c) in self.mags.iter_mut().zip(self.spectrum.iter()) {
            *m = (c.re * c.re + c.im * c.im).sqrt();
        }

        // Spectral flux for transient suppression: normalized positive magnitude
        // change versus the previous frame. Sharp broadband clicks/taps produce a
        // large spike; steady tones and sustained noise stay well below threshold.
        let mut positive_flux = 0.0f32;
        let mut mag_sum = 0.0f32;
        for (m, prev) in self.mags.iter().zip(self.prev_mags.iter_mut()) {
            let diff = *m - *prev;
            if diff > 0.0 {
                positive_flux += diff;
            }
            mag_sum += *m;
            *prev = *m;
        }
        let flux = if mag_sum > 1e-7 { positive_flux / mag_sum } else { 0.0 };
        self.last_spectral_flux = flux;
        let transient_active = self.config.transient_suppression
            && self.frames_processed > 0
            && flux > 0.6;
        let transient_target = if transient_active { 0.10 } else { 1.0 };
        if transient_target < self.transient_gain {
            // Instant attack so a click is attenuated on the same frame.
            self.transient_gain = transient_target;
        } else {
            // Smooth release avoids modulation artifacts at the end of a transient.
            self.transient_gain += 0.18 * (transient_target - self.transient_gain);
        }
        self.last_transient_gain = self.transient_gain;

        // Features + pitch (pitch updates at ~47 Hz, which is ample for speech and saves CPU).
        compute_features_from_spectrum(&self.mags, sample_rate, &mut self.features);
        let pitch = if any_nonfinite {
            None
        } else if self.frames_processed % 4 == 0 {
            detect_pitch_with_scratch(
                input,
                sample_rate,
                &mut self.pitch_buf,
                &mut self.pitch_corr,
            )
        } else {
            self.last_pitch
        };
        self.last_pitch = pitch;

        // Refresh the bin -> log-band maps when the stream sample rate changes.
        if self.band_rate != sample_rate {
            let nbins = self.mags.len();
            let nyquist = sample_rate as f32 / 2.0;
            let fmin = 40.0f32;
            let fmax = nyquist.min(8000.0).max(fmin * 1.01);
            let log_span = (fmax / fmin).ln();
            for (i, band) in self.bin_band.iter_mut().enumerate() {
                let hz = i as f32 * nyquist / (nbins.saturating_sub(1).max(1) as f32);
                let t = if hz <= fmin {
                    0.0
                } else {
                    ((hz / fmin).ln() / log_span).clamp(0.0, 0.9999)
                };
                *band = ((t * NOISE_BANDS as f32) as usize).min(NOISE_BANDS - 1) as u8;
            }
            // 64-band profile mask map (60 Hz..min(8 kHz, nyquist)), matching
            // the feature layout used by `compute_features_from_spectrum`.
            let pmin = 60.0f32;
            let pmax = nyquist.min(8000.0).max(pmin * 1.01);
            let pspan = (pmax / pmin).ln();
            for (i, band) in self.profile_bin_band.iter_mut().enumerate() {
                let hz = i as f32 * nyquist / (nbins.saturating_sub(1).max(1) as f32);
                let t = if hz <= pmin {
                    0.0
                } else {
                    ((hz / pmin).ln() / pspan).clamp(0.0, 0.9999)
                };
                *band = ((t * FEATURE_BINS as f32) as usize).min(FEATURE_BINS - 1) as u8;
            }
            self.band_rate = sample_rate;
        }

        // Bridge short unvoiced gaps (fricatives, stop closures) with the last
        // reliable pitch so the pitch gate does not drop the user's own
        // consonants, while noise (which never produced a pitch) stays low.
        let pitch_for_score = match pitch {
            Some(p) => {
                self.pitch_hold = Some(p);
                self.pitch_hold_frames = 0;
                Some(p)
            }
            None => {
                let limit = ((sample_rate as f32 * 0.12) / self.hop.max(1) as f32)
                    .ceil()
                    .clamp(2.0, 64.0) as u32;
                match self.pitch_hold {
                    Some(p) if self.pitch_hold_frames < limit => {
                        self.pitch_hold_frames += 1;
                        Some(p)
                    }
                    _ => {
                        self.pitch_hold = None;
                        None
                    }
                }
            }
        };

        // Pitch-continuity guard: if the detector locks onto a competing sound
        // (for example a TV voice) with an out-of-range pitch right after the
        // user was speaking, keep scoring with the user's last in-range pitch
        // for up to 120 ms. A voice that never produces an in-range pitch
        // (another person, noise) has no hold and is still rejected.
        let (pitch_lo, pitch_hi) = self.profile.pitch_range();
        let explicit_pitch = match pitch {
            Some(p) if p.is_finite() && p >= pitch_lo && p <= pitch_hi => true,
            _ => false,
        };
        let hold_limit = ((sample_rate as f32 * 0.12) / self.hop.max(1) as f32)
            .ceil()
            .clamp(2.0, 64.0) as u32;
        let score_pitch = if explicit_pitch {
            self.pitch_user_hold = pitch;
            self.pitch_user_hold_frames = 0;
            pitch_for_score
        } else if let Some(p) = self.pitch_user_hold {
            if self.pitch_user_hold_frames < hold_limit {
                self.pitch_user_hold_frames += 1;
                Some(p)
            } else {
                self.pitch_user_hold = None;
                pitch_for_score
            }
        } else {
            pitch_for_score
        };

        // Voice probability from the calibrated profile score.
        let breakdown = self.profile.score_breakdown(&self.features, score_pitch);
        let mut raw_prob = breakdown.score;
        self.last_profile_score = raw_prob;
        self.last_profile_spectral = breakdown.spectral;
        let profile_trained = self.profile.is_trained();

        // Spectral flatness (Wiener entropy): broadband noise/music tends to be flatter than speech.
        // Conservative penalty only kicks in above 0.45 so normal speech is unaffected.
        let flatness = spectral_flatness(&self.mags);

        // Per-band power for the adaptive noise floor.
        self.band_energy.fill(0.0);
        for (i, &m) in self.mags.iter().enumerate() {
            let b = self.bin_band[i] as usize;
            self.band_energy[b] += m * m;
        }
        // Optional neural speaker/mask model and dedicated neural VAD. All
        // buffers are preallocated; inference never allocates on the audio thread.
        self.last_ml_prob = 0.0;
        self.last_neural_vad = 0.0;
        if self.ml.is_some() || self.neural_vad.is_some() {
            build_features(
                &self.band_energy,
                self.last_rms_dbfs,
                flatness,
                flux,
                pitch,
                self.transient_gain,
                &mut self.ml_input,
            );
            if let Some(ml) = self.ml.as_mut() {
                ml.predict(&self.ml_input, &mut self.ml_output);
                self.last_ml_prob = self.ml_output.voice_prob;
            }
            if let Some(vad_net) = self.neural_vad.as_mut() {
                self.last_neural_vad = vad_net.predict(&self.ml_input);
            }
            if self.ml.is_some() {
                // Neural voice probability is a generic speech/noise prior. It
                // may only *attenuate* non-voice frames (never promote another
                // speaker or TV over the enrolled-profile decision), so enabled
                // neural isolation cannot weaken speaker isolation.
                let s = self.config.ml_strength.clamp(0.0, 1.0) * 0.6;
                raw_prob = (raw_prob * (1.0 - s * (1.0 - self.last_ml_prob))).clamp(0.0, 1.0);
            }
        }
        let noise_floor_lin = db_to_linear(self.config.noise_floor_dbfs);
        // Minimum statistics: push this frame's RMS into a 1.5 s window and use
        // the quietest frame as the background estimate (with a bias factor).
        // Pauses therefore set the floor; speech can never raise it.
        let win_len = ((sample_rate as f32 * 1.5) / self.hop.max(1) as f32)
            .ceil()
            .clamp(16.0, RMS_WINDOW_CAP as f32) as usize;
        if self.rms_cursor >= win_len {
            self.rms_cursor = 0;
        }
        self.rms_window[self.rms_cursor] = rms.max(1e-7);
        self.rms_cursor += 1;
        if self.rms_filled < RMS_WINDOW_CAP {
            self.rms_filled += 1;
        }
        // Only look at slots that hold real frames, so a short stream or the
        // first second after reset does not see phantom zero RMS values.
        let span = win_len.min(self.rms_filled).max(1);
        let mut window_min = f32::MAX;
        for &v in &self.rms_window[..span] {
            if v < window_min {
                window_min = v;
            }
        }
        let window_min = window_min.max(1e-7);
        // Small bias compensation: the minimum of the frame RMS over ~1.5 s sits
        // about 1 dB below the average background RMS. A large factor here would
        // lift the floor above the noise and collapse the VAD in speech.
        let stat_noise = (window_min * 1.15).max(noise_floor_lin * 0.1).max(1e-7);
        let effective_noise_pre = self.noise_ema.max(stat_noise);
        let pre_snr_db = linear_to_db(rms.max(1e-7) / effective_noise_pre);
        // Never learn the noise floor from a frame that has clear voice
        // evidence (an explicit in-range pitch at speaking level). Use the
        // real pitch detector result here, not the held pitch used for scoring:
        // otherwise a trained profile keeps the noise floor frozen because every
        // noise frame inherits the last held pitch.
        let voice_evidence = explicit_pitch && rms > 0.012;
        // Steady, non-pitched, quiet frames (fan, hum, room tone).
        let steady_nonpitched = pitch.is_none() && flux < 0.15 && rms < 0.09;
        if !voice_evidence {
            let alpha = self.config.adaptive_noise_attack.clamp(0.001, 0.25);
            self.noise_ema += alpha * (stat_noise - self.noise_ema);
            // Learn per-band noise only from frames near the background floor,
            // so speech that is louder than the pause level never trains it.
            let near_floor = rms < 1.6 * stat_noise;
            let noise_like = !transient_active
                && near_floor
                && (pre_snr_db < 3.0 || flatness > 0.55 || steady_nonpitched);
            if noise_like && rms > 1e-5 {
                let band_alpha = (alpha * 0.5).clamp(0.0005, 0.1);
                for (learned, &power) in self.noise_bands.iter_mut().zip(self.band_energy.iter()) {
                    if *learned <= 0.0 {
                        *learned = power.max(1e-12);
                    } else {
                        *learned = *learned * (1.0 - band_alpha) + power * band_alpha;
                    }
                }
            }
        }
        let effective_noise = self.noise_ema.max(stat_noise).max(noise_floor_lin * 0.1);

        let isolation = self.config.isolation.clamp(0.0, 1.0);
        let gate_strength = self.config.adaptive_noise_strength.clamp(0.0, 1.0);
        // Flatness penalty: broadband noise is flat, but a confident voice
        // match should not be penalized for background noise mixed into it.
        let noise_penalty = ((flatness - 0.45) / 0.35).clamp(0.0, 1.0) * 0.35 * (1.0 - 0.7 * raw_prob);

        // VAD in the dB-SNR domain: noise at the learned floor scores near 0 and
        // 2 dB above the floor is already fully open, so speech in moderate noise
        // keeps its level. The old linear curve needed >6 dB before speech
        // registered at all.
        let snr = rms / effective_noise.max(1e-7);
        let snr_db = linear_to_db(snr);
        let mut vad = ((snr_db + 1.0) / 3.0).clamp(0.0, 1.0);
        // A loud, tonal (low-flatness), pitched frame is voiced even when the
        // minimum-statistics window contains only that sound (continuous speech
        // or a sustained vowel with no pauses). Broadband noise is not affected.
        if rms > db_to_linear(-45.0) && flatness < 0.45 && pitch.is_some() {
            vad = vad.max(0.9);
        }
        if self.neural_vad.is_some() {
            // Neural VAD gates noise down (factor 0.35 at p=0) but leaves clear
            // voice at full level (factor 1.0 at p=1), so a misclassified frame
            // can never erase the user's own speech.
            let keep = 0.35 + 0.65 * self.last_neural_vad.clamp(0.0, 1.0);
            vad = (vad * keep).clamp(0.0, 1.0);
        }
        self.last_vad = vad;
        self.last_noise_dbfs = linear_to_db(effective_noise);
        // Keep a small VAD floor so quiet tails do not chop abruptly, but let
        // noise-only frames (vad near 0) fall to a low voice probability.
        let vad_soft = 0.10 + 0.90 * vad;
        let voiced_prob = (raw_prob * vad_soft * (1.0 - noise_penalty)).clamp(0.0, 1.0);
        // Soft gate: confident voice (>= 0.45) passes at full level, clearly
        // non-voice audio (<= 0.12) is fully attenuated, and the transition in
        // between is smooth. This keeps the user's own speech unmodulated even
        // when background noise lowers the match score a little.
        let gate_p = smoothstep(0.15, 0.42, voiced_prob);

        // Smoothed probability for AGC and telemetry. The gain path uses the
        // raw per-frame probability and relies on `smoothed_gain` for attack and
        // release; smoothing twice made the gate lag behind pauses and chopped
        // the user's own speech in noisy rooms.
        let smooth_a = if voiced_prob > self.voice_prob_smooth { 0.18 } else { 0.10 };
        self.voice_prob_smooth += smooth_a * (voiced_prob - self.voice_prob_smooth);
        let p = gate_p;
        self.last_voice_prob = self.voice_prob_smooth;

        // Per-band noise gates are strongest on non-matching frames (pauses,
        // other people). On a confident match the frame gate already passes the
        // voice; backing the band gates off keeps formants and consonants
        // intact instead of hollowing out the spectrum in speech-like noise.
        let band_denoise = if self.config.adaptive_noise_floor {
            isolation * gate_strength * (1.0 - p)
        } else {
            0.0
        };
        for b in 0..NOISE_BANDS {
            let target = if band_denoise <= 0.0 || self.noise_bands[b] <= 1e-12 {
                1.0
            } else {
                let band_snr = self.band_energy[b] / self.noise_bands[b];
                // Speech formants sit well above the noise band power; noise-only
                // bands sit near ratio 1. A generous knee keeps voice bands open
                // while still ducking noise-dominated bands.
                let pass = ((band_snr - 1.2) / 1.6).clamp(0.0, 1.0);
                // At most ~20 dB of attenuation per noise-only band (strength 0.9 -> ~19 dB).
                1.0 - band_denoise * (1.0 - pass)
            };
            // Smooth band gates to avoid musical noise / zipper artifacts, but
            // open fast when a confident voice frame needs the band again so
            // the first consonant after a pause is not swallowed.
            let gate_a = if target > self.band_gate[b] { 0.80 } else { 0.55 };
            self.band_gate[b] += gate_a * (target - self.band_gate[b]);
            // Neural mask: blends the predicted per-band speech gain into the
            // same smoothed gain stage (never bypasses the limiter).
            let ml_target = if self.ml.is_some() {
                let s = self.config.ml_strength.clamp(0.0, 1.0);
                1.0 - s * (1.0 - self.ml_output.mask[b].clamp(0.0, 1.0))
            } else {
                1.0
            };
            self.ml_band_gain[b] += 0.35 * (ml_target - self.ml_band_gain[b]);
        }

        // Store the most recent voiced frame for live labeling. Clear the flag on
        // unvoiced frames so repeated `me`/`not-me` commands cannot relabel stale audio.
        if vad > 0.3 {
            self.last_frame_features.copy_from_slice(&self.features);
            self.last_frame_pitch = pitch;
            self.last_frame_voiced = true;
        } else {
            self.last_frame_voiced = false;
            self.last_frame_pitch = None;
        }

        // Compute attenuation/gain mask.
        // isolation=1.0 => gate on non-me. isolation=0.0 => pass through.
        // An untrained profile cannot know "me", so the frame gate stays fully
        // open (the adaptive noise floor still works) instead of pumping speech.
        let isolation_active = profile_trained && isolation > 0.0;
        let noise_gate = ((snr_db + 6.0) / 12.0).clamp(0.0, 1.0);
        self.last_noise_gate = noise_gate;
        // A confident own-voice match passes at full unity gain: the VAD is
        // already part of `p`, so an extra noise-gate multiplier only shaved
        // level off the user's own syllables in moderate noise.
        // Broadband target gain: a confident match stays at unity, clear
        // non-voice is ducked fully, and uncertain frames keep most of their
        // level because the band gates and profile mask already reject the
        // mismatching spectrum. Squaring the rejection term avoids pumping the
        // user's own syllables when the score dips briefly in noise.
        let target_gain = if isolation_active {
            1.0 - isolation * (1.0 - p) * (1.0 - p)
        } else {
            1.0
        };

        // Smooth gain: fast attack so the first syllable after a pause is not
        // swallowed, slow release so word tails stay intact and syllables are
        // not chopped. Clearly non-matching frames (other voice, noise) are
        // rejected by the band gates and profile mask, which close faster.
        let ga = if target_gain > self.smoothed_gain { 1.0 } else { 0.06 };
        self.smoothed_gain += ga * (target_gain - self.smoothed_gain);
        self.last_isolation_gain = self.smoothed_gain;

        // Per-band profile mask: bands whose shape is far from the enrolled
        // voice (or closer to the learned not-me sound) are ducked even when
        // part of the frame matches. When the frame clearly matches, the mask
        // backs off so natural phoneme variation is preserved.
        if isolation_active {
            self.profile.band_likeness(&self.features, &mut self.band_likeness);
            // Boost is zero at p=1 so a confident match keeps its exact
            // spectrum; uncertain frames get the full per-band mask.
            let boost = 1.0 - p;
            for b in 0..FEATURE_BINS {
                let target = 1.0 - isolation * boost * (1.0 - self.band_likeness[b]);
                let mask_a = if target > self.profile_gain[b] { 0.80 } else { 0.50 };
                self.profile_gain[b] += mask_a * (target - self.profile_gain[b]);
            }
        } else {
            for g in self.profile_gain.iter_mut() {
                let mask_a = if *g < 1.0 { 0.80 } else { 0.50 };
                *g += mask_a * (1.0 - *g);
            }
        }
        self.last_profile_gain =
            self.profile_gain.iter().sum::<f32>() / FEATURE_BINS as f32;

        // Auto-level (AGC): only update when voice is present; hold otherwise to avoid
        // lifting the noise floor during pauses. When AGC is disabled, reset its
        // gain so a previously learned boost does not keep applying silently.
        let mut frame_gain = self.smoothed_gain;
        if self.config.auto_level {
            if p > 0.45 && rms > 1e-6 {
                let target_rms = db_to_linear(self.config.target_dbfs);
                let max_gain = db_to_linear(self.config.max_agc_gain_db).max(0.05);
                let desired = (target_rms / rms).clamp(0.05, max_gain);
                let agc_a = if desired < self.agc_gain { 0.03 } else { 0.005 }; // fast down, slow up
                self.agc_gain += agc_a * (desired - self.agc_gain);
            }
            frame_gain *= self.agc_gain;
        } else {
            self.agc_gain = 1.0;
        }
        // Manual gain (computed once per frame instead of twice).
        let manual = db_to_linear(self.config.gain_db);
        self.last_output_gain = frame_gain * manual;
        let final_gain = frame_gain * manual;

        // Apply gain in frequency domain (simple spectral scaler; keeps phase).
        // Also apply a gentle high-pass / low-shelf to reduce rumble and boost presence.
        let nyquist = sample_rate as f32 / 2.0;
        let bin_hz = nyquist / (self.mags.len().saturating_sub(1).max(1) as f32);
        for (i, c) in self.spectrum.iter_mut().enumerate() {
            let hz = i as f32 * bin_hz;
            // High-pass rumble cut below ~80Hz
            let hp = ((hz - 60.0) / 40.0).clamp(0.0, 1.0);
            // Presence boost 2-5kHz when voice is detected
            let presence = if self.config.presence && p > 0.4 {
                let center = 3000.0f32;
                let width = 1800.0f32;
                let t = ((hz - center) / width).abs();
                1.0 + 0.18 * (1.0 - t).max(0.0) * p
            } else {
                1.0
            };
            let band = self.bin_band[i] as usize;
            let pband = self.profile_bin_band[i] as usize;
            let denoise = self.band_gate[band] * self.ml_band_gain[band] * self.profile_gain[pband];
            let g = final_gain * hp * presence * denoise * self.transient_gain;
            c.re *= g;
            c.im *= g;
        }

        // Inverse FFT
        if self.ifft.process(&mut self.spectrum, &mut self.time_out).is_err() {
            out_hop.fill(0.0);
            return;
        }

        // Window and exact overlap-add normalization (inverse FFT is unnormalized by realfft).
        let norm = 1.0 / (self.fft_len as f32 * self.cola_norm);
        for i in 0..self.fft_len {
            self.ola[i] += self.time_out[i] * self.window[i] * norm;
        }

        // Drain hop with brickwall limiter to guarantee no clipping at extreme gains.
        let ceiling = db_to_linear(self.config.limiter_dbfs).clamp(0.1, 0.999);
        let hop = self.hop;
        let mut peak = 0.0f32;
        if self.config.true_peak_limiter {
            // Copy the finalized OLA hop and detect inter-sample peaks with 4x
            // Catmull-Rom interpolation over adjacent samples. Each sample's gain
            // requirement considers the intervals on both sides so peaks between
            // samples are attenuated too.
            for i in 0..hop {
                out_hop[i] = self.ola[i];
                self.limiter_req[i] = 1.0;
            }
            let raw_last = out_hop[hop - 1];
            let raw_second_last = if hop >= 2 { out_hop[hop - 2] } else { self.limiter_prev1 };
            // Interval spanning the previous hop boundary -> current first sample.
            if hop >= 2 {
                let peak_v = inter_sample_peak(
                    self.limiter_prev2,
                    self.limiter_prev1,
                    out_hop[0],
                    out_hop[1],
                );
                if peak_v > ceiling {
                    self.limiter_req[0] = self.limiter_req[0].min(ceiling / peak_v);
                }
            }
            for j in 0..hop.saturating_sub(1) {
                let y_m1 = if j == 0 { self.limiter_prev1 } else { out_hop[j - 1] };
                let y0 = out_hop[j];
                let y1 = out_hop[j + 1];
                let y2 = if j + 2 < hop { out_hop[j + 2] } else { y1 };
                let peak_v = inter_sample_peak(y_m1, y0, y1, y2);
                if peak_v > ceiling {
                    let scale = ceiling / peak_v;
                    self.limiter_req[j] = self.limiter_req[j].min(scale);
                    self.limiter_req[j + 1] = self.limiter_req[j + 1].min(scale);
                }
            }
            let mut gain = self.true_peak_gain;
            for i in 0..hop {
                let req = self.limiter_req[i];
                if req < gain {
                    // Instant attack when a true-peak overshoot is detected.
                    gain = req;
                } else {
                    // Smooth release (~1 ms time constant at 48 kHz).
                    gain += 0.01 * (req - gain);
                }
                let x = soft_limit(out_hop[i] * gain, ceiling);
                out_hop[i] = x;
                peak = peak.max(x.abs());
            }
            self.true_peak_gain = gain;
            self.last_true_peak_gain = gain;
            self.limiter_prev2 = raw_second_last;
            self.limiter_prev1 = raw_last;
        } else {
            self.true_peak_gain = 1.0;
            self.last_true_peak_gain = 1.0;
            for i in 0..hop {
                let raw = self.ola[i];
                out_hop[i] = raw;
            }
            self.limiter_prev2 = if hop >= 2 { out_hop[hop - 2] } else { self.limiter_prev1 };
            self.limiter_prev1 = out_hop[hop - 1];
            for i in 0..hop {
                out_hop[i] = soft_limit(out_hop[i], ceiling);
                peak = peak.max(out_hop[i].abs());
            }
        }
        self.last_peak = peak;

        // Shift OLA
        let remain = self.fft_len - self.hop;
        self.ola.copy_within(self.hop..self.fft_len, 0);
        for s in &mut self.ola[remain..] {
            *s = 0.0;
        }

        self.frames_processed += 1;
        let us = started.elapsed().as_secs_f32() * 1e6;
        let alpha = if self.frames_processed < 50 {
            1.0 / self.frames_processed as f32
        } else {
            0.01
        };
        self.avg_processing_us += alpha * (us - self.avg_processing_us);
    }

    /// Mark the last voiced frame as "me" and update the profile.
    /// Returns `true` if a voiced frame was available.
    pub fn mark_last_as_me(&mut self) -> bool {
        if self.last_frame_voiced {
            self.profile.update(&self.last_frame_features, self.last_frame_pitch, true);
            true
        } else {
            false
        }
    }

    /// Mark the last voiced frame as "not me" and update the profile.
    /// Returns `true` if a voiced frame was available.
    pub fn mark_last_as_not_me(&mut self) -> bool {
        if self.last_frame_voiced {
            self.profile.update(&self.last_frame_features, self.last_frame_pitch, false);
            true
        } else {
            false
        }
    }

    /// Extract one frame's shared feature vector and pitch for offline/control
    /// thread learning (loopback reference). Applies the same loudness gate as
    /// enrollment and returns `None` for quiet frames. Not for the audio thread
    /// because it allocates one feature vector per call.
    pub fn extract_learning_frame(
        &mut self,
        input: &[f32],
        sample_rate: u32,
    ) -> Option<(Vec<f32>, Option<f32>)> {
        let n = self.fft_len.min(input.len());
        if input[..n].iter().any(|v| !v.is_finite()) {
            return None;
        }
        let rms = frame_rms(&input[..n]);
        if rms < db_to_linear(-50.0) {
            return None;
        }
        for i in 0..self.fft_len {
            let s = if i < n { input[i] } else { 0.0 };
            self.inbuf[i] = s * self.window[i];
        }
        if self.fft.process(&mut self.inbuf, &mut self.spectrum).is_err() {
            return None;
        }
        for (m, c) in self.mags.iter_mut().zip(self.spectrum.iter()) {
            *m = (c.re * c.re + c.im * c.im).sqrt();
        }
        compute_features_from_spectrum(&self.mags, sample_rate, &mut self.features);
        let pitch = detect_pitch_with_scratch(
            input,
            sample_rate,
            &mut self.pitch_buf,
            &mut self.pitch_corr,
        );
        Some((self.features.clone(), pitch))
    }

    /// Feed a frame for learning (used during enrollment) without producing output.
    pub fn learn_frame(&mut self, input: &[f32], sample_rate: u32, is_me: bool) {
        let n = self.fft_len.min(input.len());
        if input[..n].iter().any(|v| !v.is_finite()) {
            return;
        }
        let rms = frame_rms(&input[..n]);
        if rms < db_to_linear(-50.0) {
            return;
        }
        for i in 0..self.fft_len {
            let s = if i < n { input[i] } else { 0.0 };
            self.inbuf[i] = s * self.window[i];
        }
        if self.fft.process(&mut self.inbuf, &mut self.spectrum).is_err() {
            return;
        }
        for (m, c) in self.mags.iter_mut().zip(self.spectrum.iter()) {
            *m = (c.re * c.re + c.im * c.im).sqrt();
        }
        compute_features_from_spectrum(&self.mags, sample_rate, &mut self.features);
        let pitch = detect_pitch_with_scratch(
            input,
            sample_rate,
            &mut self.pitch_buf,
            &mut self.pitch_corr,
        );
        self.profile.update(&self.features, pitch, is_me);
    }
}

fn hann_window(n: usize) -> Vec<f32> {
    if n <= 1 {
        return vec![1.0; n];
    }
    (0..n)
        .map(|i| 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / (n as f32 - 1.0)).cos()))
        .collect()
}

/// RMS that treats non-finite samples as zero.
fn sanitized_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for &s in samples {
        if s.is_finite() {
            sum += s * s;
        }
    }
    (sum / samples.len() as f32).sqrt()
}

/// Spectral flatness (geometric mean / arithmetic mean of magnitudes), 0..1.
fn spectral_flatness(mags: &[f32]) -> f32 {
    if mags.len() < 2 {
        return 0.0;
    }
    let mut log_sum = 0.0f32;
    let mut sum = 0.0f32;
    for &m in mags {
        if !m.is_finite() {
            return 0.0;
        }
        log_sum += m.max(1e-9).ln();
        sum += m;
    }
    // Digital silence must not look maximally flat/noise-like.
    if sum <= 1e-12 {
        return 0.0;
    }
    let n = mags.len() as f32;
    let geo = (log_sum / n).exp();
    let arith = sum / n;
    (geo / arith.max(1e-9)).clamp(0.0, 1.0)
}

/// Catmull-Rom cubic interpolation between `y0` (t=0) and `y1` (t=1) using
/// neighbors `y_m1` and `y2`.
fn cubic_interp(y_m1: f32, y0: f32, y1: f32, y2: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * y0)
        + (-y_m1 + y1) * t
        + (2.0 * y_m1 - 5.0 * y0 + 4.0 * y1 - y2) * t2
        + (-y_m1 + 3.0 * y0 - 3.0 * y1 + y2) * t3)
}

/// Maximum absolute value of a bandlimited interval `y0..y1`, sampled at 4x
/// (endpoints plus three interpolated points) for true-peak detection.
fn inter_sample_peak(y_m1: f32, y0: f32, y1: f32, y2: f32) -> f32 {
    let mut peak = y0.abs().max(y1.abs());
    for t in [0.25f32, 0.5, 0.75] {
        peak = peak.max(cubic_interp(y_m1, y0, y1, y2, t).abs());
    }
    peak
}

/// Soft-knee limiter whose asymptote is exactly `ceiling` (never digital full scale).
pub(crate) fn soft_limit(x: f32, ceiling: f32) -> f32 {
    if x.is_nan() {
        return 0.0;
    }
    let ax = x.abs();
    let knee = ceiling * 0.9;
    if ax <= knee {
        return x;
    }
    let span = (ceiling - knee).max(1e-4);
    let over = (ax - knee) / span;
    let limited = knee + (ceiling - knee) * over.tanh();
    x.signum() * limited.min(ceiling)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::VoiceProfile;

    fn sine(freq_hz: f32, sample_rate: u32, n: usize, amp: f32) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq_hz * i as f32 / sample_rate as f32).sin())
            .collect()
    }

    #[test]
    fn unity_gain_when_bypassing_dsp() {
        let cfg = Config {
            isolation: 0.0,
            auto_level: false,
            presence: false,
            gain_db: 0.0,
            ..Config::default()
        };
        let mut proc = Processor::new(cfg, VoiceProfile::default());
        let fft_len = proc.fft_len();
        let hop = proc.hop();
        let warmup = 40; // let smoothed gain and overlap-add reach steady state
        let total = warmup + 8;
        let input = sine(440.0, 48000, total * hop + fft_len, 0.2);
        let mut out = vec![0.0f32; hop];
        let mut produced = Vec::new();
        for k in 0..total {
            proc.process_frame(&input[k * hop..k * hop + fft_len], 48000, &mut out);
            if k >= warmup {
                produced.extend_from_slice(&out);
            }
        }
        // Drained hop k aligns with input[k * hop .. k * hop + hop].
        let offset = warmup * hop;
        let mut err = 0.0f32;
        let mut sig = 0.0f32;
        for (i, &y) in produced.iter().enumerate() {
            let expected = input[offset + i];
            err = err.max((y - expected).abs());
            sig = sig.max(expected.abs());
        }
        assert!(err < 0.005, "OLA unity gain error too large: {:.4} (signal {:.4})", err, sig);
    }

    #[test]
    fn rms_telemetry_is_unwindowed() {
        let mut proc = Processor::new(Config::default(), VoiceProfile::default());
        let mut out = vec![0.0f32; proc.hop()];
        let frame = sine(440.0, 48000, proc.fft_len(), 0.5);
        proc.process_frame(&frame, 48000, &mut out);
        // RMS of a 0.5-amplitude sine is 0.5/sqrt(2) => ~-9.03 dBFS.
        assert!((proc.last_rms_dbfs + 9.03).abs() < 0.2, "rms_dbfs={}", proc.last_rms_dbfs);
    }

    #[test]
    fn disabling_agc_resets_its_gain() {
        let mut proc = Processor::new(
            Config {
                isolation: 0.0,
                auto_level: true,
                presence: false,
                target_dbfs: -12.0,
                ..Config::default()
            },
            VoiceProfile::default(),
        );
        let quiet = sine(220.0, 48000, proc.fft_len(), 0.02);
        let mut out = vec![0.0f32; proc.hop()];
        // Let AGC ramp up toward the target on a quiet tone.
        for _ in 0..200 {
            proc.process_frame(&quiet, 48000, &mut out);
        }
        assert!(proc.agc_gain > 1.5, "AGC should have boosted, got {:.2}", proc.agc_gain);

        proc.config.auto_level = false;
        proc.process_frame(&quiet, 48000, &mut out);
        assert_eq!(proc.agc_gain, 1.0, "AGC gain must reset when disabled");
        // With AGC off and unity smoothed gain, output stays near the input level
        // (after the OLA warm-up) instead of keeping the old boost.
        for _ in 0..40 {
            proc.process_frame(&quiet, 48000, &mut out);
        }
        let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak < 0.05, "old AGC boost leaked into disabled output: peak={}", peak);
    }

    #[test]
    fn unity_gain_holds_for_latency_frame_geometries() {
        for (fft_len, hop) in [(1024usize, 256usize), (512, 128), (256, 64), (2048, 512)] {
            let cfg = Config {
                isolation: 0.0,
                auto_level: false,
                presence: false,
                gain_db: 0.0,
                fft_len,
                hop,
                ..Config::default()
            };
            let mut proc = Processor::new(cfg, VoiceProfile::default());
            assert_eq!(proc.fft_len(), fft_len);
            assert_eq!(proc.hop(), hop);
            let warmup = 40usize;
            let total = warmup + 8;
            let input = sine(440.0, 48000, total * hop + fft_len, 0.2);
            let mut out = vec![0.0f32; hop];
            let mut produced = Vec::new();
            for k in 0..total {
                proc.process_frame(&input[k * hop..k * hop + fft_len], 48000, &mut out);
                if k >= warmup {
                    produced.extend_from_slice(&out);
                }
            }
            let offset = warmup * hop;
            let mut err = 0.0f32;
            for (i, &y) in produced.iter().enumerate() {
                err = err.max((y - input[offset + i]).abs());
            }
            assert!(err < 0.005, "OLA unity gain error for {fft_len}/{hop}: {err:.4}");
        }
    }

    #[test]
    fn per_band_noise_floor_attenuates_steady_noise() {
        let mut proc_on = Processor::new(
            Config {
                isolation: 1.0,
                auto_level: false,
                presence: false,
                adaptive_noise_floor: true,
                ..Config::default()
            },
            VoiceProfile::default(),
        );
        let mut proc_off = Processor::new(
            Config {
                isolation: 1.0,
                auto_level: false,
                presence: false,
                adaptive_noise_floor: false,
                ..Config::default()
            },
            VoiceProfile::default(),
        );
        let fft_len = proc_on.fft_len();
        let hop = proc_on.hop();
        let frames = 90usize;
        // Deterministic broadband noise (LCG) so both processors see identical input.
        let mut state = 0x1234_5678u32;
        let mut input = Vec::with_capacity(frames * hop + fft_len);
        for _ in 0..input.capacity() {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            input.push(((state >> 8) as f32 / 16_777_216.0 - 0.5) * 0.2);
        }
        let mut out_on = vec![0.0f32; hop];
        let mut out_off = vec![0.0f32; hop];
        let mut energy_on = 0.0f64;
        let mut energy_off = 0.0f64;
        for k in 0..frames {
            let frame = &input[k * hop..k * hop + fft_len];
            proc_on.process_frame(frame, 48000, &mut out_on);
            proc_off.process_frame(frame, 48000, &mut out_off);
            if k >= frames - 20 {
                energy_on += out_on.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>();
                energy_off += out_off.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>();
            }
        }
        assert!(
            energy_on < energy_off * 0.6,
            "adaptive per-band floor should attenuate steady noise: on={energy_on:e} off={energy_off:e}"
        );
    }

    #[test]
    fn adaptive_noise_strength_and_reset_controls_work() {
        let mut cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            adaptive_noise_floor: true,
            adaptive_noise_strength: 0.9,
            ..Config::default()
        };
        let mut proc = Processor::new(cfg.clone(), VoiceProfile::default());
        let fft_len = proc.fft_len();
        let hop = proc.hop();
        let mut state = 0x9e37_79b9u32;
        let mut input = Vec::with_capacity(60 * hop + fft_len);
        for _ in 0..input.capacity() {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            input.push(((state >> 8) as f32 / 16_777_216.0 - 0.5) * 0.2);
        }
        let mut out = vec![0.0f32; hop];
        for k in 0..60 {
            proc.process_frame(&input[k * hop..k * hop + fft_len], 48000, &mut out);
        }
        let snap = proc.noise_snapshot();
        assert!(snap.learned_bands > 0, "expected learned bands: {snap:?}");
        assert!(snap.mean_gate < 0.9, "expected closed gates: {snap:?}");

        proc.reset_noise_floor();
        let cleared = proc.noise_snapshot();
        assert_eq!(cleared.learned_bands, 0);
        assert!((cleared.mean_gate - 1.0).abs() < 1e-6);

        // Strength 0 disables adaptive attenuation even while bands are learned.
        cfg.adaptive_noise_strength = 0.0;
        let mut proc_off = Processor::new(cfg, VoiceProfile::default());
        let mut energy = 0.0f64;
        for k in 0..60 {
            proc_off.process_frame(&input[k * hop..k * hop + fft_len], 48000, &mut out);
            if k >= 40 {
                energy += out.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>();
            }
        }
        assert!(energy > 0.0, "zero strength should pass audio through");
        assert!(proc_off.noise_snapshot().mean_gate > 0.999, "zero strength must keep gates open");
    }

    #[test]
    fn limiter_never_exceeds_ceiling() {
        assert_eq!(soft_limit(0.5, 0.94), 0.5);
        assert!(soft_limit(10.0, 0.94) <= 0.94);
        assert!(soft_limit(-10.0, 0.94) >= -0.94);
        assert!(soft_limit(10.0, 0.94) > 0.9);
        assert!(soft_limit(1e9, 0.94) <= 0.94);
        assert_eq!(soft_limit(f32::NAN, 0.94), 0.0);
        assert!(soft_limit(f32::INFINITY, 0.94) <= 0.94);
    }

    #[test]
    fn silence_flatness_is_zero_and_nonfinite_input_stays_finite() {
        assert_eq!(spectral_flatness(&[0.0; 513]), 0.0);
        let mut proc = Processor::new(Config::default(), VoiceProfile::default());
        let fft_len = proc.fft_len();
        let hop = proc.hop();
        let mut frame = vec![0.05f32; fft_len];
        frame[3] = f32::NAN;
        frame[7] = f32::INFINITY;
        let mut out = vec![0.0f32; hop];
        for _ in 0..8 {
            proc.process_frame(&frame, 48000, &mut out);
            assert!(out.iter().all(|v| v.is_finite()));
        }
        assert!(proc.last_voice_prob.is_finite());
        assert!(proc.last_rms_dbfs.is_finite());
    }

    #[test]
    fn high_isolation_suppresses_non_matching_frame() {
        let mut proc = Processor::new(
            Config { isolation: 1.0, auto_level: false, presence: false, ..Config::default() },
            VoiceProfile::default(),
        );
        let mut out = vec![0.0f32; proc.hop()];
        // Enroll a 160 Hz voice, then feed a 400 Hz tone.
        for _ in 0..50 {
            proc.learn_frame(&sine(160.0, 48000, proc.fft_len(), 0.25), 48000, true);
        }
        let probe = sine(400.0, 48000, proc.fft_len(), 0.25);
        for _ in 0..30 {
            proc.process_frame(&probe, 48000, &mut out);
        }
        assert!(proc.last_voice_prob < 0.35, "unexpected voice_prob={:.2}", proc.last_voice_prob);
    }

    #[test]
    fn noise_state_round_trips_through_export_and_import() {
        let mut proc = Processor::new(
            Config {
                isolation: 1.0,
                auto_level: false,
                presence: false,
                adaptive_noise_floor: true,
                transient_suppression: false,
                true_peak_limiter: false,
                ..Config::default()
            },
            VoiceProfile::default(),
        );
        let fft_len = proc.fft_len();
        let hop = proc.hop();
        let mut state = 0x1234_abcd_u32;
        let mut input = Vec::with_capacity(70 * hop + fft_len);
        for _ in 0..input.capacity() {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            input.push(((state >> 8) as f32 / 16_777_216.0 - 0.5) * 0.2);
        }
        let mut out = vec![0.0f32; hop];
        for k in 0..70 {
            proc.process_frame(&input[k * hop..k * hop + fft_len], 48000, &mut out);
        }
        let snap = proc.noise_snapshot();
        assert!(snap.learned_bands > 0);
        let (bands, ema) = proc.export_noise_state();

        let mut restored = Processor::new(
            Config {
                isolation: 1.0,
                auto_level: false,
                presence: false,
                adaptive_noise_floor: true,
                transient_suppression: false,
                true_peak_limiter: false,
                ..Config::default()
            },
            VoiceProfile::default(),
        );
        restored.import_noise_state(&bands, ema);
        let r = restored.noise_snapshot();
        assert_eq!(r.learned_bands, snap.learned_bands);
        assert!((r.noise_ema_dbfs - snap.noise_ema_dbfs).abs() < 0.05);
        assert!((r.mean_gate - 1.0).abs() < 1e-5, "restored gates should start open");
    }

    #[test]
    fn transient_suppression_attenuates_click_but_preserves_tone() {
        let base = Config {
            isolation: 0.0,
            auto_level: false,
            presence: false,
            adaptive_noise_floor: false,
            true_peak_limiter: false,
            ..Config::default()
        };
        let mut on = Processor::new(
            Config { transient_suppression: true, ..base.clone() },
            VoiceProfile::default(),
        );
        let mut off = Processor::new(
            Config { transient_suppression: false, ..base.clone() },
            VoiceProfile::default(),
        );
        let fft_len = on.fft_len();
        let hop = on.hop();
        let frames = 70usize;
        let mut click = vec![0.0f32; frames * hop + fft_len];
        click[20 * hop + hop / 2] = 0.8;
        let mut out_on = vec![0.0f32; hop];
        let mut out_off = vec![0.0f32; hop];
        let mut energy_on = 0.0f64;
        let mut energy_off = 0.0f64;
        for k in 0..frames {
            let frame = &click[k * hop..k * hop + fft_len];
            on.process_frame(frame, 48000, &mut out_on);
            off.process_frame(frame, 48000, &mut out_off);
            energy_on += out_on.iter().map(|&x| (x as f64).powi(2)).sum::<f64>();
            energy_off += out_off.iter().map(|&x| (x as f64).powi(2)).sum::<f64>();
        }
        assert!(energy_on < energy_off * 0.6, "click not attenuated: on={energy_on:e} off={energy_off:e}");

        // A steady voiced tone (no sharp spectral flux) should pass almost untouched.
        let tone = sine(300.0, 48000, frames * hop + fft_len, 0.2);
        let mut tone_on = 0.0f64;
        let mut tone_off = 0.0f64;
        for k in 0..frames {
            let frame = &tone[k * hop..k * hop + fft_len];
            on.process_frame(frame, 48000, &mut out_on);
            off.process_frame(frame, 48000, &mut out_off);
            if k >= frames - 20 {
                tone_on += out_on.iter().map(|&x| (x as f64).powi(2)).sum::<f64>();
                tone_off += out_off.iter().map(|&x| (x as f64).powi(2)).sum::<f64>();
            }
        }
        assert!(
            tone_on > tone_off * 0.9,
            "steady tone attenuated too much: on={tone_on:e} off={tone_off:e}"
        );
    }

    #[test]
    fn true_peak_limiter_controls_inter_sample_peaks() {
        let base = Config {
            isolation: 0.0,
            auto_level: false,
            presence: false,
            adaptive_noise_floor: false,
            transient_suppression: false,
            limiter_dbfs: -0.5,
            ..Config::default()
        };
        let mut on = Processor::new(
            Config { true_peak_limiter: true, ..base.clone() },
            VoiceProfile::default(),
        );
        let mut off = Processor::new(
            Config { true_peak_limiter: false, ..base.clone() },
            VoiceProfile::default(),
        );
        let fft_len = on.fft_len();
        let hop = on.hop();
        let frames = 90usize;
        // 6 kHz at 48 kHz (8 samples/cycle) with a 22.5-degree offset: samples
        // peak near 0.92 and the soft-limited sample peak sits below the
        // -0.5 dBFS ceiling, but the inter-sample (true) peak overshoots it.
        let freq = 6000.0f32;
        let phase = std::f32::consts::FRAC_PI_8;
        let input: Vec<f32> = (0..frames * hop + fft_len)
            .map(|i| {
                1.2 * (2.0 * std::f32::consts::PI * freq * i as f32 / 48000.0 + phase).sin()
            })
            .collect();
        let mut out_on = vec![0.0f32; hop];
        let mut out_off = vec![0.0f32; hop];
        let ceiling = db_to_linear(-0.5);
        let mut peak_on = 0.0f32;
        let mut peak_off = 0.0f32;
        for k in 0..frames {
            let frame = &input[k * hop..k * hop + fft_len];
            on.process_frame(frame, 48000, &mut out_on);
            off.process_frame(frame, 48000, &mut out_off);
            if k >= frames - 10 {
                for (i, &x) in out_on.iter().enumerate() {
                    let m1 = if i == 0 { out_on[hop - 1] } else { out_on[i - 1] };
                    let x1 = if i + 1 < hop { out_on[i + 1] } else { x };
                    let x2 = if i + 2 < hop { out_on[i + 2] } else { x1 };
                    peak_on = peak_on.max(inter_sample_peak(m1, x, x1, x2));
                }
                for (i, &x) in out_off.iter().enumerate() {
                    let m1 = if i == 0 { out_off[hop - 1] } else { out_off[i - 1] };
                    let x1 = if i + 1 < hop { out_off[i + 1] } else { x };
                    let x2 = if i + 2 < hop { out_off[i + 2] } else { x1 };
                    peak_off = peak_off.max(inter_sample_peak(m1, x, x1, x2));
                }
            }
        }
        assert!(peak_off > ceiling * 1.03, "fixture should overshoot without limiter: {peak_off}");
        assert!(
            peak_on <= ceiling * 1.02,
            "true-peak limiter did not contain overshoot: on={peak_on} ceiling={ceiling}"
        );
    }

    #[test]
    fn reconfigure_and_stream_reset_preserve_noise_and_profile() {
        let mut proc = Processor::new(
            Config {
                isolation: 1.0,
                auto_level: false,
                presence: false,
                adaptive_noise_floor: true,
                transient_suppression: false,
                true_peak_limiter: false,
                ..Config::default()
            },
            VoiceProfile::default(),
        );
        let fft_len = proc.fft_len();
        let hop = proc.hop();
        // Learn steady broadband noise plus one "me" frame.
        let mut state = 0x1357_9bdf_u32;
        let noise: Vec<f32> = (0..100 * hop + fft_len)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                ((state >> 8) as f32 / 16_777_216.0 - 0.5) * 0.2
            })
            .collect();
        let mut out = vec![0.0f32; hop];
        for k in 0..100 {
            proc.process_frame(&noise[k * hop..k * hop + fft_len], 48000, &mut out);
        }
        proc.learn_frame(&sine(180.0, 48000, fft_len, 0.3), 48000, true);
        let learned_before = proc.noise_snapshot().learned_bands;
        let me_before = proc.profile.me_count;
        assert!(learned_before > 0, "expected learned noise bands");
        assert!(me_before > 0, "expected learned profile frame");

        // Geometry change rebuilds FFT state while keeping noise + profile.
        proc.reconfigure(Config {
            fft_len: 512,
            hop: 128,
            ..proc.config.clone()
        });
        assert_eq!((proc.fft_len(), proc.hop()), (512, 128));
        assert_eq!(proc.noise_snapshot().learned_bands, learned_before);
        assert_eq!(proc.profile.me_count, me_before);
        let mut out_new = vec![0.0f32; 128];
        proc.process_frame(&sine(300.0, 48000, 512, 0.1), 48000, &mut out_new);
        assert!(out_new.iter().all(|v| v.is_finite()));
        assert!(proc.noise_snapshot().learned_bands >= learned_before);

        // Stream reset clears smoothing/OLA/limiter state but keeps noise.
        proc.reset_stream_state();
        assert_eq!(proc.noise_snapshot().learned_bands, learned_before);
    }

    #[test]
    fn noise_profile_preserves_trained_voice_over_noise() {
        let mut proc = Processor::new(
            Config {
                isolation: 1.0,
                auto_level: false,
                presence: false,
                adaptive_noise_floor: true,
                transient_suppression: false,
                true_peak_limiter: false,
                ..Config::default()
            },
            VoiceProfile::default(),
        );
        let fft_len = proc.fft_len();
        let hop = proc.hop();
        // Enroll a 160 Hz voice.
        let voice = sine(160.0, 48000, fft_len, 0.25);
        for _ in 0..50 {
            proc.learn_frame(&voice, 48000, true);
        }
        // Learn steady broadband noise with the adaptive floor.
        let mut state = 0x51f1_5eed_u32;
        let noise: Vec<f32> = (0..120 * hop + fft_len)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                ((state >> 8) as f32 / 16_777_216.0 - 0.5) * 0.2
            })
            .collect();
        let mut out = vec![0.0f32; hop];
        let mut noise_energy = 0.0f64;
        for k in 0..120 {
            proc.process_frame(&noise[k * hop..k * hop + fft_len], 48000, &mut out);
            if k >= 100 {
                noise_energy += out.iter().map(|&x| (x as f64).powi(2)).sum::<f64>();
            }
        }
        let snap = proc.noise_snapshot();
        assert!(snap.learned_bands > 0, "expected learned noise bands: {snap:?}");

        // A fresh processor with the saved noise profile should still recognize the voice.
        let (bands, ema) = proc.export_noise_state();
        let mut saved = Processor::new(
            Config {
                isolation: 1.0,
                auto_level: false,
                presence: false,
                adaptive_noise_floor: true,
                transient_suppression: false,
                true_peak_limiter: false,
                ..Config::default()
            },
            proc.profile.clone(),
        );
        saved.import_noise_state(&bands, ema);
        assert!(saved.noise_snapshot().learned_bands > 0);
        let voice_frames: Vec<f32> = (0..120 * hop + fft_len)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 160.0 * i as f32 / 48000.0).sin())
            .collect();
        let mut voice_energy = 0.0f64;
        for k in 0..120 {
            saved.process_frame(
                &voice_frames[k * hop..k * hop + fft_len],
                48000,
                &mut out,
            );
            if k >= 100 {
                voice_energy += out.iter().map(|&x| (x as f64).powi(2)).sum::<f64>();
            }
        }
        assert!(saved.last_voice_prob > 0.45, "voice should be recognized: {}", saved.last_voice_prob);
        assert!(
            voice_energy > noise_energy * 2.0,
            "noise profile should preserve trained voice: voice={voice_energy:e} noise={noise_energy:e}"
        );
    }

    #[test]
    fn speech_preservation_fixture_across_noise_gate_strength_and_attack() {
        // Deterministic regression fixture: across a sweep of per-band strength and
        // learning-rate settings, steady broadband noise is attenuated while an
        // enrolled voice is still recognized and passes at higher energy.
        let (fft_len, hop) = (1024usize, 256usize);
        let base_cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            adaptive_noise_floor: true,
            fft_len,
            hop,
            ..Config::default()
        };
        let voice_frames: Vec<f32> = (0..120 * hop + fft_len)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 160.0 * i as f32 / 48000.0).sin())
            .collect();
        let mut out = vec![0.0f32; hop];
        for &(strength, attack) in &[(0.5f32, 0.01f32), (0.9, 0.02), (0.9, 0.05), (1.0, 0.1)] {
            let cfg = Config {
                adaptive_noise_strength: strength,
                adaptive_noise_attack: attack,
                ..base_cfg.clone()
            };
            let mut proc = Processor::new(cfg, VoiceProfile::default());
            let voice = sine(160.0, 48000, fft_len, 0.25);
            for _ in 0..50 {
                proc.learn_frame(&voice, 48000, true);
            }
            let mut noise_state = 0x51f1_5eed_u32;
            let noise: Vec<f32> = (0..120 * hop + fft_len)
                .map(|_| {
                    noise_state = noise_state.wrapping_mul(1664525).wrapping_add(1013904223);
                    // ~12 dB below the fixture voice: realistic steady room noise.
                    ((noise_state >> 8) as f32 / 16_777_216.0 - 0.5) * 0.12
                })
                .collect();
            let mut noise_energy = 0.0f64;
            for k in 0..120 {
                proc.process_frame(&noise[k * hop..k * hop + fft_len], 48000, &mut out);
                if k >= 100 {
                    noise_energy += out.iter().map(|&x| (x as f64).powi(2)).sum::<f64>();
                }
            }
            assert!(
                proc.noise_snapshot().learned_bands > 0,
                "strength={strength} attack={attack}: no noise bands learned"
            );
            let mut voice_energy = 0.0f64;
            for k in 0..120 {
                proc.process_frame(
                    &voice_frames[k * hop..k * hop + fft_len],
                    48000,
                    &mut out,
                );
                if k >= 100 {
                    voice_energy += out.iter().map(|&x| (x as f64).powi(2)).sum::<f64>();
                }
            }
            assert!(
                proc.last_voice_prob > 0.45,
                "strength={strength} attack={attack}: voice not recognized (prob={})",
                proc.last_voice_prob
            );
            assert!(
                voice_energy > noise_energy * 1.5,
                "strength={strength} attack={attack}: voice should stay clear of noise (voice={voice_energy:e} noise={noise_energy:e})"
            );
        }
    }

    #[test]
    fn neural_isolation_and_vad_run_and_fallback() {
        // Neural isolation enabled: models load and inference runs in the frame path.
        let cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            adaptive_noise_floor: false,
            transient_suppression: false,
            true_peak_limiter: false,
            ml_enabled: true,
            ml_strength: 0.8,
            neural_vad: true,
            ..Config::default()
        };
        let mut proc = Processor::new(cfg, VoiceProfile::default());
        assert!(proc.ml_active(), "built-in neural model should load");
        assert!(proc.neural_vad_active(), "built-in VAD should load");
        let hop = proc.hop();
        let fft_len = proc.fft_len();
        let mut out = vec![0.0f32; hop];
        let voiced = sine(160.0, 48000, fft_len, 0.25);
        for _ in 0..30 {
            proc.process_frame(&voiced, 48000, &mut out);
        }
        assert!(out.iter().all(|v| v.is_finite()));
        assert!(proc.last_ml_prob.is_finite());
        assert!(proc.last_neural_vad.is_finite());

        // Invalid custom model path must fall back to the DSP path, not fail.
        let fallback_cfg = Config {
            ml_enabled: true,
            ml_model: Some("/definitely/missing/model.muml".into()),
            neural_vad: true,
            vad_model: Some("/definitely/missing/vad.muml".into()),
            ..Config::default()
        };
        let mut fallback = Processor::new(fallback_cfg, VoiceProfile::default());
        assert!(!fallback.ml_active());
        assert!(!fallback.neural_vad_active());
        for _ in 0..5 {
            fallback.process_frame(&voiced, 48000, &mut out);
        }
        assert!(out.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn neural_stage_preserves_own_voice_and_reduces_noise() {
        use crate::profile::read_wav_mono;
        let (speech, rate) = read_wav_mono(std::path::Path::new("fixtures/speech-a-room-clean.wav")).unwrap();
        let (noise, _) = read_wav_mono(std::path::Path::new("fixtures/noise-room.wav")).unwrap();
        let base = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            adaptive_noise_floor: true,
            transient_suppression: false,
            true_peak_limiter: false,
            fft_len: 1024,
            hop: 256,
            ..Config::default()
        };
        let mut profile = VoiceProfile::default();
        {
            let mut learner = Processor::new(base.clone(), VoiceProfile::default());
            let fft = learner.fft_len();
            let hop = learner.hop();
            let mut k = 0;
            while k * hop + fft <= speech.len() {
                learner.learn_frame(&speech[k * hop..k * hop + fft], rate, true);
                k += 1;
            }
            profile = learner.profile;
        }
        assert!(profile.is_trained(), "speaker fixture must train a profile");
        let render = |ml: bool, signal: &[f32]| -> f64 {
            let cfg = Config {
                ml_enabled: ml,
                ml_strength: 0.85,
                neural_vad: ml,
                ..base.clone()
            };
            let mut proc = Processor::new(cfg, profile.clone());
            let fft = proc.fft_len();
            let hop = proc.hop();
            let mut out = vec![0.0f32; hop];
            let mut energy = 0.0f64;
            let mut k = 0;
            while k * hop + fft <= signal.len() {
                proc.process_frame(&signal[k * hop..k * hop + fft], rate, &mut out);
                energy += out.iter().map(|&v| (v as f64).powi(2)).sum::<f64>();
                k += 1;
            }
            energy
        };
        let speech_off = render(false, &speech);
        let speech_on = render(true, &speech);
        let noise_off = render(false, &noise);
        let noise_on = render(true, &noise);
        let speech_db = 10.0 * (speech_on.max(1e-20) / speech_off.max(1e-20)).log10();
        let noise_db = 10.0 * (noise_on.max(1e-20) / noise_off.max(1e-20)).log10();
        eprintln!("neural stage: own-voice delta {speech_db:.2} dB, room-noise delta {noise_db:.2} dB");
        assert!(
            speech_db > -1.5,
            "neural stage must not attenuate the enrolled user's own speech (delta {speech_db:.2} dB)"
        );
        assert!(
            noise_db < -1.0,
            "neural stage must reduce room noise (delta {noise_db:.2} dB)"
        );
    }

    /// Diagnostic: dump the exact ML feature vectors and clean-reference mask
    /// targets for all WAV fixtures (`cargo test -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn debug_dump_ml_fixture_features() {
        use crate::profile::read_wav_mono;
        let dir = std::path::Path::new("fixtures");
        let cfg = Config {
            isolation: 0.0,
            auto_level: false,
            presence: false,
            adaptive_noise_floor: false,
            transient_suppression: true,
            true_peak_limiter: false,
            ml_enabled: true,
            neural_vad: true,
            ..Config::default()
        };
        let mut dump = String::new();
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|x| x.to_str()) == Some("wav")).collect();
        files.sort();
        for path in files {
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            let (sig, rate) = read_wav_mono(&path).unwrap();
            let clean_path = if name.ends_with("-noisy") {
                dir.join(format!("{}-clean.wav", name.trim_end_matches("-noisy")))
            } else {
                path.clone()
            };
            let (clean, _) = read_wav_mono(&clean_path).unwrap();
            let mut p = Processor::new(cfg.clone(), VoiceProfile::default());
            let mut c = Processor::new(cfg.clone(), VoiceProfile::default());
            let fft = p.fft_len();
            let hop = p.hop();
            let mut out = vec![0.0f32; hop];
            let mut k = 0usize;
            let noise_file = name.starts_with("noise-");
            while k * hop + fft <= sig.len() && k * hop + fft <= clean.len() {
                let frame = &sig[k * hop..k * hop + fft];
                p.process_frame(frame, rate, &mut out);
                let cframe = &clean[k * hop..k * hop + fft];
                c.process_frame(cframe, rate, &mut out);
                let mut target = [0.06f32; ML_MASK_BANDS];
                let mut label = 0.0f32;
                if !noise_file {
                    let peak = c.band_energy.iter().cloned().fold(0.0f32, f32::max).max(1e-20);
                    for b in 0..ML_MASK_BANDS {
                        let rel = 10.0 * (c.band_energy[b] / peak).max(1e-12).log10();
                        target[b] = ((rel + 40.0) / 20.0).clamp(0.05, 1.0);
                    }
                    label = if c.last_rms_dbfs > -45.0 { 1.0 } else { 0.0 };
                }
                dump.push_str(&format!("{}\t{}\t{:.3}", name, k, label));
                for v in &target { dump.push_str(&format!("\t{:.4}", v)); }
                for v in &p.ml_input { dump.push_str(&format!("\t{:.5}", v)); }
                dump.push_str(&format!("\t{:.4}\t{:.4}\t{:.4}\n", p.last_ml_prob, p.last_neural_vad, p.last_rms_dbfs));
                k += 1;
            }
            let preds: Vec<(f32, f32)> = dump.lines().filter(|l| l.starts_with(&format!("{}\t", name))).map(|l| {
                let cols: Vec<&str> = l.split('\t').collect();
                (cols[cols.len()-3].parse().unwrap(), cols[cols.len()-2].parse().unwrap())
            }).collect();
            let n = preds.len().max(1) as f32;
            let mean_ml = preds.iter().map(|x| x.0).sum::<f32>() / n;
            let mean_vad = preds.iter().map(|x| x.1).sum::<f32>() / n;
            eprintln!("fixture {name}: frames={} mean_ml={:.3} mean_neural_vad={:.3}", preds.len(), mean_ml, mean_vad);
        }
        std::fs::write("/tmp/ml_features.tsv", &dump).unwrap();
        eprintln!("wrote /tmp/ml_features.tsv ({} rows)", dump.lines().count());
    }
}
