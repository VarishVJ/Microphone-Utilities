use crate::dsp::Processor;
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FEATURE_BINS: usize = 64; // mel-like log-spaced bins over voice range
pub const PROFILE_VERSION: u32 = 2;

fn default_profile_version() -> u32 {
    // Missing marker means a legacy (pre-version / v1) profile that is migrated on load.
    0
}

fn default_feature_bins() -> u32 {
    0
}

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
    /// Schema/version marker. Missing/legacy version 0 or 1 is migrated to 2.
    #[serde(default = "default_profile_version")]
    pub version: u32,
    /// Feature-bin layout marker (v2; 64 log-spaced bins).
    #[serde(default = "default_feature_bins")]
    pub feature_bins: u32,
    /// Embedded CRC32 integrity checksum (`crc32:xxxxxxxx`) over the profile data.
    #[serde(default)]
    pub checksum: String,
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
            version: PROFILE_VERSION,
            feature_bins: FEATURE_BINS as u32,
            checksum: String::new(),
        }
    }
}

impl VoiceProfile {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read profile {}", path.display()))?;
        Self::from_toml(&text, path)
    }

    /// Load a profile if present; only a missing file yields a fresh default.
    /// A corrupt/unreadable profile is an error so callers never silently
    /// overwrite the user's trained profile with an empty one.
    pub fn load_or_default(path: &Path) -> Result<Self> {
        match std::fs::metadata(path) {
            Ok(_) => Self::load(path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("failed to read profile {}", path.display())),
        }
    }

    fn from_toml(text: &str, path: &Path) -> Result<Self> {
        let mut p: Self = toml::from_str(text)
            .with_context(|| format!("failed to parse profile {}", path.display()))?;
        if p.version > PROFILE_VERSION {
            return Err(anyhow!(
                "profile {} uses schema version {}, but this build only supports up to version {}; upgrade Microphone Utilities or export the profile from the newer build",
                path.display(),
                p.version,
                PROFILE_VERSION
            ));
        }
        let legacy = p.version < 2;
        if p.me_mean.len() != FEATURE_BINS || p.not_me_mean.len() != FEATURE_BINS {
            return Err(anyhow!(
                "profile {} has invalid feature vector size (me={}, not_me={}, expected {})",
                path.display(),
                p.me_mean.len(),
                p.not_me_mean.len(),
                FEATURE_BINS
            ));
        }
        if p.me_mean.iter().chain(p.not_me_mean.iter()).any(|v| !v.is_finite()) {
            return Err(anyhow!(
                "profile {} contains non-finite feature values",
                path.display()
            ));
        }
        if legacy {
            // Version 0/1 profiles predate the embedded checksum and bin-layout
            // marker; accept them only with the v1 64-bin layout and migrate in memory.
            if p.feature_bins != 0 && p.feature_bins != FEATURE_BINS as u32 {
                return Err(anyhow!(
                    "profile {} has unsupported feature bin layout {} (expected {})",
                    path.display(),
                    p.feature_bins,
                    FEATURE_BINS
                ));
            }
            repair_pitch_metadata(&mut p);
            p.version = PROFILE_VERSION;
            p.feature_bins = FEATURE_BINS as u32;
            p.checksum = p.compute_checksum();
            Ok(p)
        } else {
            if p.feature_bins != FEATURE_BINS as u32 {
                return Err(anyhow!(
                    "profile {} uses feature bin layout {}, but this build expects {} bins; re-enroll or migrate the profile",
                    path.display(),
                    p.feature_bins,
                    FEATURE_BINS
                ));
            }
            if p.checksum.trim().is_empty() {
                return Err(anyhow!(
                    "profile {} is missing its embedded v{} checksum; re-export or migrate the profile",
                    path.display(),
                    PROFILE_VERSION
                ));
            }
            // Verify the checksum over the raw parsed fields first; repairing
            // pitch metadata must not turn a valid but slightly out-of-range
            // stored value into a checksum mismatch.
            let expected = p.compute_checksum();
            if !p.checksum.eq_ignore_ascii_case(&expected) {
                return Err(anyhow!(
                    "profile {} failed checksum verification (stored {}, computed {}); the file is corrupt or was edited",
                    path.display(),
                    p.checksum,
                    expected
                ));
            }
            repair_pitch_metadata(&mut p);
            Ok(p)
        }
    }

    /// Deterministic CRC32 over the numeric profile payload (all fields except
    /// the checksum string itself), independent of TOML whitespace/key ordering.
    fn compute_checksum(&self) -> String {
        let mut h = crc32fast::Hasher::new();
        h.update(&self.version.to_le_bytes());
        h.update(&self.feature_bins.to_le_bytes());
        h.update(&self.me_count.to_le_bytes());
        h.update(&self.not_me_count.to_le_bytes());
        for v in self
            .me_mean
            .iter()
            .chain(self.not_me_mean.iter())
            .chain(std::iter::once(&self.me_pitch_min))
            .chain(std::iter::once(&self.me_pitch_max))
            .chain(std::iter::once(&self.me_pitch_mean))
            .chain(std::iter::once(&self.me_pitch_m2))
        {
            h.update(&v.to_bits().to_le_bytes());
        }
        h.update(&self.me_pitch_n.to_le_bytes());
        format!("crc32:{:08x}", h.finalize())
    }

    fn prepared_for_save(&self) -> Result<Self> {
        let mut prepared = self.clone();
        prepared.version = PROFILE_VERSION;
        prepared.feature_bins = FEATURE_BINS as u32;
        prepared.checksum = prepared.compute_checksum();
        Ok(prepared)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let prepared = self.prepared_for_save()?;
        let text = toml::to_string_pretty(&prepared).context("failed to serialize profile")?;
        crate::config::write_atomic(path, &text)
    }

    /// Write a validated copy of this profile for backup/transfer.
    pub fn export_to(&self, path: &Path) -> Result<()> {
        let prepared = self.prepared_for_save()?;
        let text = toml::to_string_pretty(&prepared).context("failed to serialize profile")?;
        crate::config::write_atomic(path, &text)
    }

    /// Copy an existing profile to `<path>.bak` before overwriting it.
    /// Returns the backup path when a file existed.
    pub fn backup_existing(path: &Path) -> Result<Option<std::path::PathBuf>> {
        match std::fs::metadata(path) {
            Ok(_) => {
                let mut old = path.as_os_str().to_os_string();
                old.push(".bak");
                let backup = std::path::PathBuf::from(old);
                std::fs::copy(path, &backup).with_context(|| {
                    format!(
                        "failed to back up profile {} to {}",
                        path.display(),
                        backup.display()
                    )
                })?;
                Ok(Some(backup))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("failed to inspect profile {}", path.display())),
        }
    }

    pub fn is_trained(&self) -> bool {
        self.me_count >= 50
    }

    pub fn summary(&self, path: &Path) -> String {
        let (pmin, pmax) = self.pitch_range();
        format!(
            "Voice profile: {}\n  schema: v{} (feature bins: {}, checksum: {})\n  trained: {}\n  me frames: {}\n  not-me frames: {}\n  pitch mean: {:.1} Hz\n  pitch range: {:.1} - {:.1} Hz\n  bins: {}",
            path.display(),
            self.version,
            self.feature_bins,
            if self.checksum.is_empty() { "pending" } else { "ok" },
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
                    self.me_pitch_m2 = (self.me_pitch_m2 + delta * delta2).max(0.0);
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

        // Pitch acts as a strong gate when a reliable pitch is detected: an out-of-range
        // fundamental (e.g. a different household member or TV voice) must not pass just
        // because log-spectral shapes can look similar. Unknown pitch stays permissive.
        let pitch_factor = match pitch_hz {
            Some(p) if p > 50.0 && p < 500.0 => 0.05 + 0.95 * pitch_score,
            _ => 0.85,
        };
        let blended = if self.me_pitch_n >= 10 {
            spectral * pitch_factor
        } else {
            spectral
        };
        blended.clamp(0.0, 1.0)
    }

    pub fn learn_from_wav(&mut self, path: &Path, is_me: bool) -> Result<()> {
        let (mono, sample_rate) = read_wav_mono(path)?;
        // Use the exact same feature extraction path as live processing (FFT + log bands).
        let mut proc = Processor::new(crate::config::Config::default(), self.clone());
        let frame_size = proc.fft_len();
        let hop = proc.hop();
        let mut count = 0u64;
        let mut i = 0usize;
        while i + frame_size <= mono.len() {
            let before = if is_me { proc.profile.me_count } else { proc.profile.not_me_count };
            proc.learn_frame(&mono[i..i + frame_size], sample_rate, is_me);
            let after = if is_me { proc.profile.me_count } else { proc.profile.not_me_count };
            if after > before { count += 1; }
            i += hop;
        }
        if count == 0 {
            return Err(anyhow!("no voiced frames found in {}", path.display()));
        }
        *self = proc.profile;
        Ok(())
    }
}

/// Read any supported WAV (8/16/24/32-bit int or 32-bit float) and mix it down to mono f32.
pub fn read_wav_mono(path: &Path) -> Result<(Vec<f32>, u32)> {
    let mut reader = hound::WavReader::open(path)
        .with_context(|| format!("failed to open WAV {}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;
    let sample_rate = spec.sample_rate;
    if sample_rate == 0 || sample_rate > 768_000 {
        return Err(anyhow!(
            "WAV {} has an invalid sample rate ({} Hz)",
            path.display(),
            sample_rate
        ));
    }
    let mut samples: Vec<f32> = Vec::new();
    match spec.sample_format {
        hound::SampleFormat::Float => {
            for s in reader.samples::<f32>() {
                samples.push(s.with_context(|| format!("failed to decode WAV sample in {}", path.display()))?);
            }
        }
        hound::SampleFormat::Int if spec.bits_per_sample <= 8 => {
            // 8-bit PCM WAV is unsigned 0..255 on disk; hound already converts it
            // to signed-centered -128..127, so dividing by 128 centers it at 0.
            for s in reader.samples::<i32>() {
                let s = s.with_context(|| format!("failed to decode WAV sample in {}", path.display()))?;
                samples.push(s as f32 / 128.0);
            }
        }
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample.saturating_sub(1))) as f32;
            for s in reader.samples::<i32>() {
                let s = s.with_context(|| format!("failed to decode WAV sample in {}", path.display()))?;
                samples.push(s as f32 / max);
            }
        }
    }
    if samples.is_empty() {
        return Err(anyhow!("WAV contains no samples: {}", path.display()));
    }
    let mut mono: Vec<f32> = Vec::with_capacity(samples.len() / channels);
    for frame in samples.chunks(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum / frame.len() as f32);
    }
    Ok((mono, sample_rate))
}

/// Write mono f32 samples as a 16-bit PCM WAV.
pub fn write_wav_mono(path: &Path, sample_rate: u32, samples: &[f32]) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .with_context(|| format!("failed to create WAV {}", path.display()))?;
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        writer.write_sample(v)?;
    }
    writer.finalize()?;
    Ok(())
}

/// Repair legacy/partial pitch metadata rather than letting NaN or an inverted
/// range leak into the out-of-range pitch gate.
fn repair_pitch_metadata(p: &mut VoiceProfile) {
    if p.me_pitch_n > 0
        && (!p.me_pitch_mean.is_finite() || !p.me_pitch_m2.is_finite() || p.me_pitch_m2 < 0.0)
    {
        p.me_pitch_mean = 0.0;
        p.me_pitch_m2 = 0.0;
        p.me_pitch_n = 0;
    }
    if !p.me_pitch_min.is_finite()
        || !p.me_pitch_max.is_finite()
        || p.me_pitch_min <= 0.0
        || p.me_pitch_max <= p.me_pitch_min
    {
        p.me_pitch_min = 85.0;
        p.me_pitch_max = 320.0;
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

/// Compute features from a real-FFT magnitude spectrum (length n/2+1).
/// Used identically for live processing, enrollment, and offline WAV labeling.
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
/// Allocates scratch buffers; use `detect_pitch_with_scratch` on the audio thread.
#[cfg(test)]
pub fn detect_pitch(frame: &[f32], sample_rate: u32) -> Option<f32> {
    let max_lag = ((sample_rate as f32 / 60.0) as usize).min(frame.len().saturating_sub(2));
    let mut scratch = vec![0.0f32; frame.len()];
    let mut correlations = vec![0.0f32; max_lag + 1];
    detect_pitch_with_scratch(frame, sample_rate, &mut scratch, &mut correlations)
}

/// Allocation-free pitch detector backing the live DSP path. `buf` must be at
/// least `frame.len()` long and `correlations` at least the 60 Hz lag + 1.
pub fn detect_pitch_with_scratch(
    frame: &[f32],
    sample_rate: u32,
    buf: &mut [f32],
    correlations: &mut [f32],
) -> Option<f32> {
    let n = frame.len();
    if n < 256 || buf.len() < n {
        return None;
    }
    // Remove DC. A rectangular window keeps the autocorrelation peak unbiased at low
    // fundamental frequencies where only a few periods fit in the frame.
    let mean: f32 = frame.iter().sum::<f32>() / n as f32;
    let mut energy = 0.0f32;
    for (dst, &s) in buf[..n].iter_mut().zip(frame.iter()) {
        let v = s - mean;
        *dst = v;
        energy += v * v;
    }
    if energy < 1e-6 {
        return None;
    }

    let min_lag = (sample_rate as f32 / 500.0) as usize; // 500 Hz max
    let max_lag = ((sample_rate as f32 / 60.0) as usize).min(n - 2); // 60 Hz min
    if min_lag >= max_lag || correlations.len() <= max_lag {
        return None;
    }

    let mut best_lag = 0usize;
    let mut best_corr = 0.0f32;
    // Energy-normalized autocorrelation
    for lag in min_lag..=max_lag {
        let mut corr = 0.0f32;
        let mut j = 0usize;
        while j + lag < n {
            corr += buf[j] * buf[j + lag];
            j += 1;
        }
        let norm = corr / energy;
        correlations[lag] = norm;
        if norm > best_corr {
            best_corr = norm;
            best_lag = lag;
        }
    }

    if best_corr < 0.5 || best_lag == 0 {
        return None;
    }
    // Parabolic interpolation around the peak for sub-sample lag accuracy.
    let refined_lag = if best_lag > min_lag && best_lag < max_lag {
        let y0 = correlations[best_lag - 1];
        let y1 = correlations[best_lag];
        let y2 = correlations[best_lag + 1];
        let denom = y0 - 2.0 * y1 + y2;
        if denom.abs() > 1e-9 {
            let delta = (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5);
            best_lag as f32 + delta
        } else {
            best_lag as f32
        }
    } else {
        best_lag as f32
    };
    Some(sample_rate as f32 / refined_lag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sine(freq_hz: f32, sample_rate: u32, n: usize, amp: f32) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (2.0 * PI * freq_hz * i as f32 / sample_rate as f32).sin())
            .collect()
    }

    #[test]
    fn pitch_detection_finds_fundamental() {
        let frame = sine(150.0, 48000, 1024, 0.3);
        let pitch = detect_pitch(&frame, 48000).expect("should detect pitch");
        assert!((pitch - 150.0).abs() < 3.0, "detected {:.1} Hz, expected ~150 Hz", pitch);
    }

    #[test]
    fn pitch_detection_rejects_silence() {
        assert_eq!(detect_pitch(&vec![0.0; 1024], 48000), None);
    }

    #[test]
    fn cosine_similarity_basics() {
        assert!((cosine_similarity(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-5);
        assert!((cosine_similarity(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-5);
        assert!(cosine_similarity(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-5);
    }

    #[test]
    fn profile_prefers_enrolled_voice() {
        let mut proc = Processor::new(crate::config::Config::default(), VoiceProfile::default());
        for _ in 0..40 {
            proc.learn_frame(&sine(160.0, 48000, 1024, 0.25), 48000, true);
            proc.learn_frame(&sine(260.0, 48000, 1024, 0.25), 48000, false);
        }
        // Score an "me"-like frame vs a "not-me"-like frame using learned means directly.
        let me_feat = proc.profile.me_mean.clone();
        let not_me_feat = proc.profile.not_me_mean.clone();
        assert!(proc.profile.score(&me_feat, Some(160.0)) > proc.profile.score(&not_me_feat, Some(260.0)));
        let mut f = [0.0; FEATURE_BINS];
        compute_features_from_spectrum(&vec![0.1; 513], 48000, &mut f);
        assert_eq!(f.len(), FEATURE_BINS);
    }

    #[test]
    fn wav_round_trip_16_bit() {
        let path = std::env::temp_dir().join(format!("mu_test_{}_16.wav", std::process::id()));
        let src = sine(220.0, 48000, 2048, 0.4);
        write_wav_mono(&path, 48000, &src).unwrap();
        let (read, rate) = read_wav_mono(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(rate, 48000);
        assert_eq!(read.len(), src.len());
        for (a, b) in src.iter().zip(read.iter()) {
            assert!((a - b).abs() < 1e-4, "{} vs {}", a, b);
        }
    }

    #[test]
    fn wav_reads_unsigned_8_bit_centered() {
        use hound::{WavSpec, WavWriter};
        let path = std::env::temp_dir().join(format!("mu_test_{}_8.wav", std::process::id()));
        let spec = WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 8,
            sample_format: hound::SampleFormat::Int,
        };
        {
            let mut w = WavWriter::create(&path, spec).unwrap();
            for v in [0u8, 64, 128, 192, 255] {
                // hound takes signed -128..127 for 8-bit and writes (sample + 128).
                w.write_sample((v as i16 - 128) as i8 as i32).unwrap();
            }
            w.finalize().unwrap();
        }
        let (samples, rate) = read_wav_mono(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(rate, 8000);
        assert_eq!(samples.len(), 5);
        assert!((samples[0] - (-1.0)).abs() < 0.01);
        assert!((samples[1] - (-0.5)).abs() < 0.01);
        assert!((samples[2] - 0.0).abs() < 0.01);
        assert!((samples[3] - 0.5).abs() < 0.01);
        assert!((samples[4] - 0.9921875).abs() < 0.01);
    }

    #[test]
    fn load_or_default_handles_missing_and_corrupt_profiles() {
        let dir = std::env::temp_dir().join(format!("mu_profile_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.toml");
        assert!(VoiceProfile::load_or_default(&missing).unwrap().me_count == 0);

        let corrupt = dir.join("corrupt.toml");
        std::fs::write(&corrupt, "me_mean = [1.0, 2.0\n").unwrap();
        assert!(VoiceProfile::load_or_default(&corrupt).is_err());
        assert!(VoiceProfile::load(&corrupt).is_err());

        let wrong_len = dir.join("wrong_len.toml");
        std::fs::write(&wrong_len, "me_mean = [0.0]\nnot_me_mean = [0.0]\n").unwrap();
        assert!(VoiceProfile::load_or_default(&wrong_len).is_err());

        let nan = dir.join("nan.toml");
        let mut bad = VoiceProfile::default();
        bad.me_mean[0] = f32::NAN;
        std::fs::write(&nan, toml::to_string(&bad).unwrap()).unwrap();
        assert!(VoiceProfile::load_or_default(&nan).is_err());

        // Future schema versions are rejected instead of being silently reset.
        let future = dir.join("future.toml");
        let mut newer = VoiceProfile::default();
        newer.version = PROFILE_VERSION + 1;
        std::fs::write(&future, toml::to_string(&newer).unwrap()).unwrap();
        let err = VoiceProfile::load(&future).unwrap_err().to_string();
        assert!(err.contains("schema version"), "unexpected error: {err}");

        // A legacy v1 profile (no checksum/feature_bins fields) is migrated to v2.
        let legacy = dir.join("legacy.toml");
        let text = toml::to_string(&VoiceProfile::default())
            .unwrap()
            .lines()
            .filter(|l| {
                let t = l.trim_start();
                !t.starts_with("version =")
                    && !t.starts_with("feature_bins =")
                    && !t.starts_with("checksum =")
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&legacy, text).unwrap();
        let loaded = VoiceProfile::load(&legacy).unwrap();
        assert_eq!(loaded.version, PROFILE_VERSION);
        assert_eq!(loaded.feature_bins, FEATURE_BINS as u32);
        assert!(loaded.checksum.starts_with("crc32:"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profile_checksum_round_trips_and_rejects_tampering() {
        let dir = std::env::temp_dir().join(format!("mu_profile_checksum_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut profile = VoiceProfile::default();
        profile.me_count = 120;
        profile.not_me_count = 35;
        profile.me_mean[3] = 0.125;
        let path = dir.join("profile.toml");
        profile.save(&path).unwrap();
        let loaded = VoiceProfile::load(&path).unwrap();
        assert_eq!(loaded.version, PROFILE_VERSION);
        assert_eq!(loaded.feature_bins, FEATURE_BINS as u32);
        assert_eq!(loaded.me_count, 120);
        assert!(loaded.checksum.starts_with("crc32:"));

        // Tampering with any numeric field without updating the checksum is rejected.
        let text = std::fs::read_to_string(&path).unwrap();
        let tampered = text.replace("me_count = 120", "me_count = 121");
        assert_ne!(text, tampered);
        let bad_path = dir.join("tampered.toml");
        std::fs::write(&bad_path, tampered).unwrap();
        let err = VoiceProfile::load(&bad_path).unwrap_err().to_string();
        assert!(err.contains("checksum verification"), "unexpected error: {err}");

        // Missing checksum in a v2 file is rejected instead of silently accepted.
        let no_checksum = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("checksum ="))
            .collect::<Vec<_>>()
            .join("\n");
        let missing_path = dir.join("missing_checksum.toml");
        std::fs::write(&missing_path, no_checksum).unwrap();
        let err = VoiceProfile::load(&missing_path).unwrap_err().to_string();
        assert!(err.contains("missing its embedded"), "unexpected error: {err}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pitch_scratch_path_matches_allocating_wrapper() {
        let frame = sine(180.0, 48000, 1024, 0.3);
        let expected = detect_pitch(&frame, 48000).expect("pitch");
        let mut buf = vec![0.0f32; frame.len()];
        let mut corr = vec![0.0f32; 1024];
        let got = detect_pitch_with_scratch(&frame, 48000, &mut buf, &mut corr).expect("pitch");
        assert_eq!(expected, got);
    }

    #[test]
    fn wav_reads_float_and_downmixes_stereo() {
        use hound::{WavSpec, WavWriter};
        let path = std::env::temp_dir().join(format!("mu_test_{}_f32.wav", std::process::id()));
        let spec = WavSpec {
            channels: 2,
            sample_rate: 44100,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        {
            let mut w = WavWriter::create(&path, spec).unwrap();
            for _ in 0..16 {
                w.write_sample(0.2f32).unwrap();
                w.write_sample(0.6f32).unwrap();
            }
            w.finalize().unwrap();
        }
        let (samples, rate) = read_wav_mono(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(rate, 44100);
        assert_eq!(samples.len(), 16);
        assert!(samples.iter().all(|&s| (s - 0.4).abs() < 1e-5));
    }
}
