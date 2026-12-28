use crate::config::Config;
use crate::profile::{
    compute_features_from_spectrum, db_to_linear, detect_pitch_with_scratch, frame_rms,
    linear_to_db, VoiceProfile, FEATURE_BINS,
};
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;
use std::time::Instant;

/// Log-spaced bands used by the per-band adaptive noise floor.
const NOISE_BANDS: usize = 24;
/// Preallocated scratch for the allocation-free autocorrelation pitch detector.
/// Covers frames up to 4096 samples and sample rates up to 192 kHz.
const PITCH_SCRATCH: usize = 8192;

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
        Self {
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
            bin_band,
            band_rate: 0,
            noise_bands: [0.0; NOISE_BANDS],
            band_energy: [0.0; NOISE_BANDS],
            band_gate: [1.0; NOISE_BANDS],
            pitch_buf: vec![0.0f32; PITCH_SCRATCH],
            pitch_corr: vec![0.0f32; PITCH_SCRATCH],
            features: vec![0.0f32; FEATURE_BINS],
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
        }
    }

    pub fn hop(&self) -> usize {
        self.hop
    }

    pub fn fft_len(&self) -> usize {
        self.fft_len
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
    }

    /// Current adaptive noise floor state for IPC `noise-status` and debugging.
    pub fn noise_snapshot(&self) -> NoiseSnapshot {
        let learned_bands = self.noise_bands.iter().filter(|&&v| v > 1e-12).count();
        let mean_gate = self.band_gate.iter().sum::<f32>() / NOISE_BANDS as f32;
        NoiseSnapshot {
            learned_bands,
            mean_gate,
            noise_ema_dbfs: linear_to_db(self.noise_ema.sqrt()),
        }
    }

    /// Process a mono input frame (length fft_len) and write fft_len samples into `out`,
    /// overlap-adding into the internal OLA buffer. Caller should drain `hop` samples per call.
    /// Returns the number of samples produced (always hop).
    pub fn process_frame(&mut self, input: &[f32], sample_rate: u32, out_hop: &mut [f32]) {
        let started = Instant::now();
        let n = self.fft_len.min(input.len());
        // True (unwindowed) frame RMS for VAD/AGC/telemetry; the Hann window
        // would otherwise under-report loudness by ~3 dB.
        let rms = frame_rms(&input[..n]);
        self.last_rms_dbfs = linear_to_db(rms);
        // Windowed copy
        for i in 0..self.fft_len {
            let s = if i < n { input[i] } else { 0.0 };
            self.inbuf[i] = s * self.window[i];
        }

        // Forward FFT
        if self.fft.process(&mut self.inbuf, &mut self.spectrum).is_err() {
            out_hop.fill(0.0);
            return;
        }

        // Magnitudes
        for (m, c) in self.mags.iter_mut().zip(self.spectrum.iter()) {
            *m = (c.re * c.re + c.im * c.im).sqrt();
        }

        // Features + pitch (pitch updates at ~47 Hz, which is ample for speech and saves CPU).
        compute_features_from_spectrum(&self.mags, sample_rate, &mut self.features);
        let pitch = if self.frames_processed % 4 == 0 {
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

        // Refresh the bin -> log-band map when the stream sample rate changes.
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
            self.band_rate = sample_rate;
        }

        // Voice probability from profile
        let raw_prob = self.profile.score(&self.features, pitch);

        // Spectral flatness (Wiener entropy): broadband noise/music tends to be flatter than speech.
        // Conservative penalty only kicks in above 0.45 so normal speech is unaffected.
        let flatness = spectral_flatness(&self.mags);

        // Per-band power for the adaptive noise floor.
        self.band_energy.fill(0.0);
        for (i, &m) in self.mags.iter().enumerate() {
            let b = self.bin_band[i] as usize;
            self.band_energy[b] += m * m;
        }
        let noise_like = raw_prob < 0.35 || flatness > 0.55;
        // Noise floor tracking (only when not very voice-like; flat steady noise is
        // tracked even with an untrained profile so hum/fan bands can be identified).
        let noise_floor_lin = db_to_linear(self.config.noise_floor_dbfs);
        if noise_like {
            let alpha = self.config.adaptive_noise_attack.clamp(0.001, 0.25);
            self.noise_ema = self.noise_ema * (1.0 - alpha) + rms.max(1e-7) * alpha;
            if rms > 1e-5 {
                for (learned, &power) in self.noise_bands.iter_mut().zip(self.band_energy.iter()) {
                    if *learned <= 0.0 {
                        *learned = power.max(1e-12);
                    } else {
                        *learned = *learned * (1.0 - alpha) + power * alpha;
                    }
                }
            }
        }
        let effective_noise = self.noise_ema.max(noise_floor_lin * 0.1);

        let isolation = self.config.isolation.clamp(0.0, 1.0);
        let gate_strength = self.config.adaptive_noise_strength.clamp(0.0, 1.0);
        let denoise_strength = if self.config.adaptive_noise_floor { isolation * gate_strength } else { 0.0 };
        for b in 0..NOISE_BANDS {
            let target = if denoise_strength <= 0.0 || self.noise_bands[b] <= 1e-12 {
                1.0
            } else {
                let band_snr = self.band_energy[b] / self.noise_bands[b];
                let pass = ((band_snr - 1.25) / 2.25).clamp(0.0, 1.0);
                // At most ~20 dB of attenuation per noise-only band (strength 0.9 -> ~19 dB).
                1.0 - denoise_strength * (1.0 - pass)
            };
            // Smooth band gates to avoid musical noise / zipper artifacts.
            self.band_gate[b] += 0.35 * (target - self.band_gate[b]);
        }

        let noise_penalty = ((flatness - 0.45) / 0.35).clamp(0.0, 1.0) * 0.35;

        // VAD: combine RMS gate, profile score, and flatness penalty
        let snr = rms / effective_noise.max(1e-7);
        let vad = ((snr - 1.5) / 2.5).clamp(0.0, 1.0); // 0 when near noise floor
        let voiced_prob = (raw_prob * vad * (1.0 - noise_penalty)).clamp(0.0, 1.0);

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
        // target gain: 1.0 when me, (1-isolation) when not me, scaled by vad
        let target_gain = (1.0 - isolation) + isolation * p;
        // Also apply a noise gate when well below noise floor
        let noise_gate = ((snr - 0.8) / 1.2).clamp(0.0, 1.0);
        let target_gain = target_gain * (0.05 + 0.95 * noise_gate);

        // Smooth gain
        let ga = if target_gain > self.smoothed_gain { 0.15 } else { 0.08 };
        self.smoothed_gain += ga * (target_gain - self.smoothed_gain);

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
        self.last_output_gain = frame_gain * db_to_linear(self.config.gain_db);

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
            let denoise = self.band_gate[self.bin_band[i] as usize];
            let g = final_gain * hp * presence * denoise;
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

        // Drain hop with brickwall soft-knee limiter to guarantee no clipping at extreme gains.
        let ceiling = db_to_linear(self.config.limiter_dbfs).clamp(0.1, 0.999);
        let mut peak = 0.0f32;
        for i in 0..self.hop {
            let x = soft_limit(self.ola[i], ceiling);
            out_hop[i] = x;
            peak = peak.max(x.abs());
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

    /// Feed a frame for learning (used during enrollment) without producing output.
    pub fn learn_frame(&mut self, input: &[f32], sample_rate: u32, is_me: bool) {
        let n = self.fft_len.min(input.len());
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
    (0..n)
        .map(|i| 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / (n as f32 - 1.0)).cos()))
        .collect()
}

/// Spectral flatness (geometric mean / arithmetic mean of magnitudes), 0..1.
fn spectral_flatness(mags: &[f32]) -> f32 {
    if mags.len() < 2 {
        return 0.0;
    }
    let mut log_sum = 0.0f32;
    let mut sum = 0.0f32;
    for &m in mags {
        log_sum += m.max(1e-9).ln();
        sum += m;
    }
    let n = mags.len() as f32;
    let geo = (log_sum / n).exp();
    let arith = sum / n;
    (geo / arith.max(1e-9)).clamp(0.0, 1.0)
}

/// Soft-knee limiter that asymptotes to 1.0 without hard digital clipping.
fn soft_limit(x: f32, ceiling: f32) -> f32 {
    let ax = x.abs();
    if ax <= ceiling {
        return x;
    }
    let over = (ax - ceiling) / (1.0 - ceiling);
    let limited = ceiling + (1.0 - ceiling) * over.tanh();
    x.signum() * limited.min(1.0)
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
        assert!(soft_limit(10.0, 0.94) <= 1.0);
        assert!(soft_limit(-10.0, 0.94) >= -1.0);
        assert!(soft_limit(10.0, 0.94) > 0.94);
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
}
