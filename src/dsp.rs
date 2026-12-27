use crate::config::Config;
use crate::profile::{
    compute_features_from_spectrum, db_to_linear, detect_pitch, frame_rms, linear_to_db,
    VoiceProfile, FEATURE_BINS,
};
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Per-frame processing state. Owns FFT buffers and smoothing state.
pub struct Processor {
    pub config: Config,
    pub profile: VoiceProfile,

    // FFT
    fft: Arc<dyn RealToComplex<f32>>,
    ifft: Arc<dyn realfft::ComplexToReal<f32>>,
    fft_len: usize,
    window: Vec<f32>,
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

    // Feature buffer
    features: Vec<f32>,

    // Recent frame capture for live labeling
    last_frame_features: Vec<f32>,
    last_frame_pitch: Option<f32>,
    last_frame_voiced: bool,

    // Metrics
    pub last_voice_prob: f32,
    pub last_rms_dbfs: f32,
    pub last_pitch: Option<f32>,
}

impl Processor {
    pub fn new(config: Config, profile: VoiceProfile) -> Self {
        let fft_len = 1024usize;
        let hop = fft_len / 4;
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_len);
        let ifft = planner.plan_fft_inverse(fft_len);
        let spectrum = fft.make_output_vec();
        let inbuf = fft.make_input_vec();
        let time_out = ifft.make_output_vec();
        let window = hann_window(fft_len);
        let mags = vec![0.0f32; spectrum.len()];
        Self {
            config,
            profile,
            fft,
            ifft,
            fft_len,
            window,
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
            features: vec![0.0f32; FEATURE_BINS],
            last_frame_features: vec![0.0f32; FEATURE_BINS],
            last_frame_pitch: None,
            last_frame_voiced: false,
            last_voice_prob: 0.0,
            last_rms_dbfs: -90.0,
            last_pitch: None,
        }
    }

    pub fn hop(&self) -> usize {
        self.hop
    }

    pub fn fft_len(&self) -> usize {
        self.fft_len
    }

    /// Process a mono input frame (length fft_len) and write fft_len samples into `out`,
    /// overlap-adding into the internal OLA buffer. Caller should drain `hop` samples per call.
    /// Returns the number of samples produced (always hop).
    pub fn process_frame(&mut self, input: &[f32], sample_rate: u32, out_hop: &mut [f32]) {
        let n = self.fft_len.min(input.len());
        // Windowed copy
        for i in 0..self.fft_len {
            let s = if i < n { input[i] } else { 0.0 };
            self.inbuf[i] = s * self.window[i];
        }

        // RMS / VAD
        let rms = frame_rms(&self.inbuf);
        let rms_db = linear_to_db(rms);
        self.last_rms_dbfs = rms_db;

        // Forward FFT
        if self.fft.process(&mut self.inbuf, &mut self.spectrum).is_err() {
            out_hop.fill(0.0);
            return;
        }

        // Magnitudes
        for (m, c) in self.mags.iter_mut().zip(self.spectrum.iter()) {
            *m = (c.re * c.re + c.im * c.im).sqrt();
        }

        // Features + pitch
        compute_features_from_spectrum(&self.mags, sample_rate, &mut self.features);
        let pitch = detect_pitch(input, sample_rate);
        self.last_pitch = pitch;

        // Voice probability from profile
        let raw_prob = self.profile.score(&self.features, pitch);

        // Noise floor tracking (only when not very voice-like)
        let noise_floor_lin = db_to_linear(self.config.noise_floor_dbfs);
        if raw_prob < 0.35 {
            let alpha = 0.02;
            self.noise_ema = self.noise_ema * (1.0 - alpha) + rms.max(1e-7) * alpha;
        }
        let effective_noise = self.noise_ema.max(noise_floor_lin * 0.1);

        // VAD: combine RMS gate and profile score
        let snr = rms / effective_noise.max(1e-7);
        let vad = ((snr - 1.5) / 2.5).clamp(0.0, 1.0); // 0 when near noise floor
        let voiced_prob = (raw_prob * vad).clamp(0.0, 1.0);

        // Smooth probability to avoid musical noise / pumping
        let smooth_a = if voiced_prob > self.voice_prob_smooth { 0.12 } else { 0.06 };
        self.voice_prob_smooth += smooth_a * (voiced_prob - self.voice_prob_smooth);
        let p = self.voice_prob_smooth;
        self.last_voice_prob = p;

        // Store last voiced frame for live labeling
        if vad > 0.3 {
            self.last_frame_features.copy_from_slice(&self.features);
            self.last_frame_pitch = pitch;
            self.last_frame_voiced = true;
        }

        // Compute attenuation/gain mask.
        // isolation=1.0 => hard gate on non-me. isolation=0.0 => pass through.
        let isolation = self.config.isolation.clamp(0.0, 1.0);
        // target gain: 1.0 when me, (1-isolation) when not me, scaled by vad
        let target_gain = (1.0 - isolation) + isolation * p;
        // Also apply a noise gate when well below noise floor
        let noise_gate = ((snr - 0.8) / 1.2).clamp(0.0, 1.0);
        let target_gain = target_gain * (0.05 + 0.95 * noise_gate);

        // Smooth gain
        let ga = if target_gain > self.smoothed_gain { 0.15 } else { 0.08 };
        self.smoothed_gain += ga * (target_gain - self.smoothed_gain);

        // Auto-level (AGC): only when voice is present
        let mut frame_gain = self.smoothed_gain;
        if self.config.auto_level && p > 0.45 && rms > 1e-6 {
            let target_rms = db_to_linear(self.config.target_dbfs);
            let desired = (target_rms / rms).clamp(0.05, db_to_linear(self.config.max_agc_gain_db));
            let agc_a = if desired < self.agc_gain { 0.03 } else { 0.005 }; // fast down, slow up
            self.agc_gain += agc_a * (desired - self.agc_gain);
            frame_gain *= self.agc_gain;
        } else if self.config.auto_level {
            // Gently decay AGC toward 1.0 when no voice
            self.agc_gain += 0.001 * (1.0 - self.agc_gain);
            frame_gain *= self.agc_gain;
        }

        // Manual gain
        let manual = db_to_linear(self.config.gain_db);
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
            let g = final_gain * hp * presence;
            c.re *= g;
            c.im *= g;
        }

        // Inverse FFT
        if self.ifft.process(&mut self.spectrum, &mut self.time_out).is_err() {
            out_hop.fill(0.0);
            return;
        }

        // Window and overlap-add normalize
        let norm = 1.0 / (self.fft_len as f32 / self.hop as f32 / 2.0); // approximate COLA norm for Hann
        for i in 0..self.fft_len {
            self.ola[i] += self.time_out[i] * self.window[i] * norm / self.fft_len as f32;
        }

        // Drain hop
        for i in 0..self.hop {
            out_hop[i] = self.ola[i].clamp(-1.0, 1.0);
        }
        // Shift OLA
        let remain = self.fft_len - self.hop;
        self.ola.copy_within(self.hop..self.fft_len, 0);
        for s in &mut self.ola[remain..] {
            *s = 0.0;
        }
    }

    /// Mark the last voiced frame as "me" and update the profile.
    pub fn mark_last_as_me(&mut self) {
        if self.last_frame_voiced {
            self.profile.update(&self.last_frame_features, self.last_frame_pitch, true);
        }
    }

    /// Mark the last voiced frame as "not me" and update the profile.
    pub fn mark_last_as_not_me(&mut self) {
        if self.last_frame_voiced {
            self.profile.update(&self.last_frame_features, self.last_frame_pitch, false);
        }
    }

    /// Feed a frame for learning (used during enrollment) without producing output.
    pub fn learn_frame(&mut self, input: &[f32], sample_rate: u32, is_me: bool) {
        let n = self.fft_len.min(input.len());
        for i in 0..self.fft_len {
            let s = if i < n { input[i] } else { 0.0 };
            self.inbuf[i] = s * self.window[i];
        }
        let rms = frame_rms(&self.inbuf);
        if rms < db_to_linear(-50.0) {
            return;
        }
        if self.fft.process(&mut self.inbuf, &mut self.spectrum).is_err() {
            return;
        }
        for (m, c) in self.mags.iter_mut().zip(self.spectrum.iter()) {
            *m = (c.re * c.re + c.im * c.im).sqrt();
        }
        compute_features_from_spectrum(&self.mags, sample_rate, &mut self.features);
        let pitch = detect_pitch(input, sample_rate);
        self.profile.update(&self.features, pitch, is_me);
    }
}

fn hann_window(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / (n as f32 - 1.0)).cos()))
        .collect()
}
