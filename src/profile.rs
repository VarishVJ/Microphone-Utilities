use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::path::Path;

pub const FEATURE_BINS: usize = 64; // mel-like log-spaced bins over voice range

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceProfile {
    /// Mean feature vector for "me" frames.
    pub me_mean: Vec<f32>,
    /// Mean feature vector for "not me" frames.
    pub not_me_mean: Vec<f32>,
    /// How many frames contributed to "me".
    pub me_count: u64,
    /// How many frames contributed to "not me".
    pub not_me_count: u64,
    /// Estimated fundamental pitch range (Hz) for "me".
    pub me_pitch_min: f32,
    pub me_pitch_max: f32,
    /// Running pitch stats for "me".
    pub me_pitch_mean: f32,
    pub me_pitch_m2: f32,
    pub me_pitch_n: u64,
    /// Schema/version marker.
    pub version: u32,
}

impl Default for VoiceProfile {
    fn default() -> Self {
        Self {
            me_mean: vec![0.0; FEATURE_BINS],
            not_me_mean: vec![0.0; FEATURE_BINS],
            me_count: 0,
            not_me_count: 0,
            me_pitch_min: 85.0,
            me_pitch_max: 320.0,
            me_pitch_mean: 0.0,
            me_pitch_m2: 0.0,
            me_pitch_n: 0,
            version: 1,
        }
    }
}

impl VoiceProfile {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read profile {}", path.display()))?;
        let p: Self = toml::from_str(&text).context("failed to parse profile TOML")?;
        Ok(p)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).context("failed to serialize profile")?;
        std::fs::write(path, text).with_context(|| format!("failed to write {}", path.display()))?;
        Ok(())
    }

    pub fn is_trained(&self) -> bool {
        self.me_count >= 50
    }

    pub fn summary(&self, path: &Path) -> String {
        let (pmin, pmax) = self.pitch_range();
        format!(
            "Voice profile: {}\n  trained: {}\n  me frames: {}\n  not-me frames: {}\n  pitch mean: {:.1} Hz\n  pitch range: {:.1} - {:.1} Hz\n  bins: {}",
            path.display(),
            self.is_trained(),
            self.me_count,
            self.not_me_count,
            if self.me_pitch_n > 0 { self.me_pitch_mean } else { 0.0 },
            pmin,
            pmax,
            self.me_mean.len()
        )
    }

    pub fn pitch_range(&self) -> (f32, f32) {
        if self.me_pitch_n < 10 {
            return (self.me_pitch_min, self.me_pitch_max);
        }
        let var = if self.me_pitch_n > 1 { self.me_pitch_m2 / (self.me_pitch_n as f32 - 1.0) } else { 0.0 };
        let std = var.max(0.0).sqrt();
        let min = (self.me_pitch_mean - 2.5 * std).max(60.0);
        let max = (self.me_pitch_mean + 2.5 * std).min(500.0);
        (min.min(max - 20.0), max)
    }

    /// Update profile with a feature frame labeled as me / not-me.
    pub fn update(&mut self, features: &[f32], pitch_hz: Option<f32>, is_me: bool) {
        if features.len() != self.me_mean.len() {
            return;
        }
        let (mean, count) = if is_me {
            (&mut self.me_mean, &mut self.me_count)
        } else {
            (&mut self.not_me_mean, &mut self.not_me_count)
        };
        *count += 1;
        let n = *count as f32;
        // Exponential-ish moving mean after warmup for adaptability.
        let alpha = if n < 200.0 { 1.0 / n } else { 0.005 };
        for (m, &x) in mean.iter_mut().zip(features.iter()) {
            *m += alpha * (x - *m);
        }

        if is_me {
            if let Some(p) = pitch_hz {
                if p.is_finite() && p > 50.0 && p < 500.0 {
                    self.me_pitch_n += 1;
                    let delta = p - self.me_pitch_mean;
                    self.me_pitch_mean += delta / self.me_pitch_n as f32;
                    let delta2 = p - self.me_pitch_mean;
                    self.me_pitch_m2 += delta * delta2;
                }
            }
        }
    }

    /// Score how likely a frame is the enrolled user. Returns (score 0..1, reasons).
    /// Combines spectral similarity and pitch match.
    pub fn score(&self, features: &[f32], pitch_hz: Option<f32>) -> f32 {
        let sim_me = cosine_similarity(features, &self.me_mean);
        let sim_not_me = cosine_similarity(features, &self.not_me_mean);

        // Map similarity difference to 0..1.
        let spectral = if self.not_me_count > 20 {
            let delta = sim_me - sim_not_me; // -2..2 typically small
            sigmoid(delta * 6.0)
        } else if self.me_count > 20 {
            // Only "me" data: use absolute similarity against me.
            ((sim_me + 1.0) * 0.5).clamp(0.0, 1.0)
        } else {
            // Untrained: be permissive but still prefer voice-like frames (handled by VAD upstream).
            0.5
        };

        let pitch_score = match pitch_hz {
            Some(p) if p > 50.0 && p < 500.0 => {
                let (min, max) = self.pitch_range();
                if p >= min && p <= max {
                    1.0
                } else {
                    // Soft falloff outside range
                    let dist = if p < min { min - p } else { p - max };
                    (-dist / 40.0).exp()
                }
            }
            _ => 0.5, // unknown pitch -> neutral
        };

        // Blend: spectral dominates, pitch refines (especially useful for similar-sounding household members).
        let blended = if self.me_pitch_n >= 10 {
            0.65 * spectral + 0.35 * pitch_score
        } else {
            spectral
        };
        blended.clamp(0.0, 1.0)
    }

    pub fn learn_from_wav(&mut self, path: &Path, is_me: bool) -> Result<()> {
        let mut reader = hound::WavReader::open(path)
            .with_context(|| format!("failed to open WAV {}", path.display()))?;
        let spec = reader.spec();
        let channels = spec.channels.max(1) as usize;
        let sample_rate = spec.sample_rate;
        let samples: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => reader.samples::<f32>().filter_map(|s| s.ok()).collect(),
            hound::SampleFormat::Int => {
                let max = (1i64 << (spec.bits_per_sample.saturating_sub(1))) as f32;
                reader.samples::<i32>().filter_map(|s| s.ok()).map(|s| s as f32 / max).collect()
            }
        };
        if samples.is_empty() {
            return Err(anyhow!("WAV contains no samples: {}", path.display()));
        }
        // Mix to mono
        let mut mono: Vec<f32> = Vec::with_capacity(samples.len() / channels);
        for frame in samples.chunks(channels) {
            let sum: f32 = frame.iter().copied().sum();
            mono.push(sum / frame.len() as f32);
        }

        let frame_size = 1024usize;
        let hop = 512usize;
        let mut feats = vec![0.0f32; FEATURE_BINS];
        let mut count = 0u64;
        let mut i = 0usize;
        while i + frame_size <= mono.len() {
            let frame = &mono[i..i + frame_size];
            if frame_rms(frame) > db_to_linear(-50.0) {
                compute_features(frame, sample_rate, &mut feats);
                let pitch = detect_pitch(frame, sample_rate);
                self.update(&feats, pitch, is_me);
                count += 1;
            }
            i += hop;
        }
        if count == 0 {
            return Err(anyhow!("no voiced frames found in {}", path.display()));
        }
        Ok(())
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na <= 1e-9 || nb <= 1e-9 {
        return 0.0;
    }
    (dot / (na.sqrt() * nb.sqrt())).clamp(-1.0, 1.0)
}

pub fn db_to_linear(db: f32) -> f32 {
    10.0f32.powf(db / 20.0)
}

pub fn linear_to_db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

pub fn frame_rms(frame: &[f32]) -> f32 {
    if frame.is_empty() { return 0.0; }
    let sum: f32 = frame.iter().map(|s| s * s).sum();
    (sum / frame.len() as f32).sqrt()
}

/// Compute a compact log-mel-like magnitude feature vector for a frame.
/// `out` must have length FEATURE_BINS.
pub fn compute_features(frame: &[f32], sample_rate: u32, out: &mut [f32]) {
    let n = frame.len();
    out.fill(0.0);
    if n == 0 { return; }

    // Simple Hann-windowed DFT magnitudes via Goertzel-style bins is overkill to write;
    // use a small real FFT via rustfft/realfft from the caller in the processor.
    // This fallback computes coarse band energies in the time domain using zero-crossing
    // and bandpassed energy approximations is not ideal. Instead we do a direct DFT
    // for the small fixed sizes we use (1024) only when called standalone (enrollment).
    // For live processing we use `compute_features_from_spectrum` below.
    // Direct DFT (O(n*bins)) - fine for enrollment/offline.
    let mut windowed = vec![0.0f32; n];
    for i in 0..n {
        let w = 0.5 * (1.0 - (2.0 * PI * i as f32 / (n as f32 - 1.0)).cos());
        windowed[i] = frame[i] * w;
    }
    let min_hz = 60.0f32;
    let max_hz = (sample_rate as f32 * 0.45).min(8000.0);
    for (b, outv) in out.iter_mut().enumerate() {
        let t = b as f32 / (FEATURE_BINS as f32 - 1.0);
        let hz = min_hz * (max_hz / min_hz).powf(t);
        let k = (hz * n as f32 / sample_rate as f32).round() as usize;
        if k == 0 || k >= n / 2 { continue; }
        // Goertzel for a single bin
        let w = 2.0 * PI * k as f32 / n as f32;
        let coeff = 2.0 * w.cos();
        let mut s1 = 0.0f32;
        let mut s2 = 0.0f32;
        for &x in &windowed {
            let s0 = x + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
        *outv = (power.max(1e-12)).ln();
    }
    // Normalize
    normalize_vec(out);
}

/// Compute features from a real-FFT magnitude spectrum (length n/2+1).
pub fn compute_features_from_spectrum(mags: &[f32], sample_rate: u32, out: &mut [f32]) {
    out.fill(0.0);
    let n_bins = mags.len();
    if n_bins == 0 { return; }
    let nyquist = sample_rate as f32 / 2.0;
    let min_hz = 60.0f32;
    let max_hz = nyquist.min(8000.0);
    for (b, outv) in out.iter_mut().enumerate() {
        let t0 = b as f32 / FEATURE_BINS as f32;
        let t1 = (b + 1) as f32 / FEATURE_BINS as f32;
        let hz0 = min_hz * (max_hz / min_hz).powf(t0);
        let hz1 = min_hz * (max_hz / min_hz).powf(t1);
        let i0 = ((hz0 / nyquist) * (n_bins as f32 - 1.0)).round() as usize;
        let i1 = ((hz1 / nyquist) * (n_bins as f32 - 1.0)).round() as usize;
        let i1 = i1.max(i0 + 1).min(n_bins);
        let i0 = i0.min(n_bins.saturating_sub(1));
        let mut sum = 0.0f32;
        let mut count = 0usize;
        for m in &mags[i0..i1] {
            sum += m * m;
            count += 1;
        }
        let avg = if count > 0 { sum / count as f32 } else { 1e-12 };
        *outv = avg.max(1e-12).ln();
    }
    normalize_vec(out);
}

fn normalize_vec(v: &mut [f32]) {
    let mut mean = 0.0f32;
    for &x in v.iter() { mean += x; }
    mean /= v.len().max(1) as f32;
    let mut var = 0.0f32;
    for x in v.iter_mut() { *x -= mean; var += *x * *x; }
    let std = (var / v.len().max(1) as f32).sqrt().max(1e-6);
    for x in v.iter_mut() { *x /= std; }
}

/// Simple autocorrelation pitch detector. Returns Hz if confident.
pub fn detect_pitch(frame: &[f32], sample_rate: u32) -> Option<f32> {
    let n = frame.len();
    if n < 256 { return None; }
    // Remove DC
    let mean: f32 = frame.iter().sum::<f32>() / n as f32;
    let mut buf: Vec<f32> = frame.iter().map(|s| s - mean).collect();
    // Apply Hann window
    for i in 0..n {
        let w = 0.5 * (1.0 - (2.0 * PI * i as f32 / (n as f32 - 1.0)).cos());
        buf[i] *= w;
    }
    let energy: f32 = buf.iter().map(|s| s * s).sum();
    if energy < 1e-6 { return None; }

    let min_lag = (sample_rate as f32 / 500.0) as usize; // 500 Hz max
    let max_lag = ((sample_rate as f32 / 60.0) as usize).min(n - 2); // 60 Hz min
    if min_lag >= max_lag { return None; }

    let mut best_lag = 0usize;
    let mut best_corr = 0.0f32;
    // Normalized autocorrelation
    for lag in min_lag..=max_lag {
        let mut corr = 0.0f32;
        let mut e1 = 0.0f32;
        let mut e2 = 0.0f32;
        let mut j = 0usize;
        while j + lag < n {
            let a = buf[j];
            let b = buf[j + lag];
            corr += a * b;
            e1 += a * a;
            e2 += b * b;
            j += 1;
        }
        let denom = (e1 * e2).sqrt().max(1e-9);
        let norm = corr / denom;
        if norm > best_corr {
            best_corr = norm;
            best_lag = lag;
        }
    }

    if best_corr < 0.6 || best_lag == 0 {
        return None;
    }
    Some(sample_rate as f32 / best_lag as f32)
}
