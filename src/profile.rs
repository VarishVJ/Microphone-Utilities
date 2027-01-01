use crate::dsp::Processor;
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FEATURE_BINS: usize = 64; // mel-like log-spaced bins over voice range
pub const FEATURE_FLOOR_DB: f32 = 40.0; // relative per-frame floor for log-band features
pub const PROFILE_VERSION: u32 = 3;
pub const MIN_TRAINED_FRAMES: u64 = 50;
pub const MIN_MATCH_FRAMES: u64 = 20;
/// Prior per-band variance used for legacy migration and early frames.
const VARIANCE_PRIOR: f32 = 0.25;

fn default_profile_version() -> u32 {
    // Missing marker means a legacy (pre-version / v1) profile that is migrated on load.
    0
}

fn default_feature_bins() -> u32 {
    0
}

/// Detailed result of comparing one feature frame with the profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchBreakdown {
    /// Final voice-match probability 0..1.
    pub score: f32,
    /// Spectral component before the pitch gate.
    pub spectral: f32,
    /// Multiplicative pitch gate factor.
    pub pitch_factor: f32,
    /// RMS distance from the "me" centroid (lower is closer).
    pub distance_me: f32,
    /// RMS distance from the "not me" centroid, when one is learned.
    pub distance_not_me: Option<f32>,
    /// True when enough frames exist for real scoring (false = neutral 0.5).
    pub ready: bool,
}

/// Compact enrollment-quality score derived from the stored profile statistics.
/// Used by `profile info`, the GUI summary and the benchmark diagnostics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfileQuality {
    /// Overall quality score, 0..=100.
    pub score: u8,
    /// Short human-readable grade: `untrained`, `weak`, `fair`, `good`, `excellent`.
    pub grade: &'static str,
    /// Self-match probability (0..1) when the profile can score frames.
    pub self_score: f32,
    /// Gap between the self match and the not-me reference (when available).
    pub separation_gap: Option<f32>,
    /// Number of enrolled frames that contributed a reliable pitch.
    pub pitch_frames: u64,
}

impl ProfileQuality {
    pub fn line(&self) -> String {
        match self.separation_gap {
            Some(gap) => format!(
                "quality: {}/100 ({}) - self match {:.2}, not-me gap {:+.2}, {} pitch frames",
                self.score, self.grade, self.self_score, gap, self.pitch_frames
            ),
            None => format!(
                "quality: {}/100 ({}) - self match {:.2}, no not-me reference yet, {} pitch frames",
                self.score, self.grade, self.self_score, self.pitch_frames
            ),
        }
    }
}

fn rms_distance(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for i in 0..n {
        let d = a[i] - b[i];
        sum += d * d;
    }
    (sum / n as f32).sqrt()
}

fn mean_variance(var: &[f32]) -> f32 {
    if var.is_empty() {
        return VARIANCE_PRIOR;
    }
    let sum: f32 = var
        .iter()
        .filter(|v| v.is_finite() && **v > 0.0)
        .map(|v| v.clamp(0.01, 4.0))
        .sum();
    sum / var.len() as f32
}

/// RMS distance scale derived from per-band variance, clamped so a nearly
/// deterministic enrollment cannot make every frame look infinitely far away.
fn variance_sigma(var: &[f32]) -> f32 {
    mean_variance(var).sqrt().clamp(0.30, 1.25)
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
    /// Per-band variance of "me" features (schema v3), used to calibrate
    /// spectral-distance scoring and the per-band isolation mask.
    #[serde(default)]
    pub me_var: Vec<f32>,
    /// Per-band variance of "not me" features (schema v3).
    #[serde(default)]
    pub not_me_var: Vec<f32>,
    /// Schema/version marker. Legacy version 0/1/2 profiles migrate to v3 on load.
    #[serde(default = "default_profile_version")]
    pub version: u32,
    /// Feature-bin layout marker (v2+; 64 log-spaced bins).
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
            me_var: vec![VARIANCE_PRIOR; FEATURE_BINS],
            not_me_var: vec![VARIANCE_PRIOR; FEATURE_BINS],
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

    pub(crate) fn from_toml(text: &str, path: &Path) -> Result<Self> {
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
        if p.version < 2 {
            // Version 0/1 profiles predate the embedded checksum and bin-layout
            // marker; accept them only with the 64-bin layout and migrate in memory.
            if p.feature_bins != 0 && p.feature_bins != FEATURE_BINS as u32 {
                return Err(anyhow!(
                    "profile {} has unsupported feature bin layout {} (expected {})",
                    path.display(),
                    p.feature_bins,
                    FEATURE_BINS
                ));
            }
            repair_pitch_metadata(&mut p);
            p.migrate_to_current();
            Ok(p)
        } else if p.version == 2 {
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
                    "profile {} is missing its embedded v2 checksum; re-export or migrate the profile",
                    path.display()
                ));
            }
            let expected = p.compute_checksum_v2();
            if !p.checksum.eq_ignore_ascii_case(&expected) {
                return Err(anyhow!(
                    "profile {} failed checksum verification (stored {}, computed {}); the file is corrupt or was edited",
                    path.display(),
                    p.checksum,
                    expected
                ));
            }
            repair_pitch_metadata(&mut p);
            p.migrate_to_current();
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
            if p.me_var.len() != FEATURE_BINS || p.not_me_var.len() != FEATURE_BINS {
                return Err(anyhow!(
                    "profile {} is missing its v{} per-band variance metadata; re-enroll or migrate the profile",
                    path.display(),
                    PROFILE_VERSION
                ));
            }
            if p.me_var.iter().chain(p.not_me_var.iter()).any(|v| !v.is_finite() || *v < 0.0) {
                return Err(anyhow!(
                    "profile {} contains invalid variance values",
                    path.display()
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

    /// Upgrade a verified legacy profile in memory to the current schema.
    fn migrate_to_current(&mut self) {
        let defaults = VoiceProfile::default();
        if self.me_var.len() != FEATURE_BINS {
            self.me_var = defaults.me_var.clone();
        }
        if self.not_me_var.len() != FEATURE_BINS {
            self.not_me_var = defaults.not_me_var.clone();
        }
        for v in self.me_var.iter_mut().chain(self.not_me_var.iter_mut()) {
            if !v.is_finite() || *v <= 0.0 {
                *v = VARIANCE_PRIOR;
            } else {
                *v = v.clamp(0.01, 4.0);
            }
        }
        self.version = PROFILE_VERSION;
        self.feature_bins = FEATURE_BINS as u32;
        self.checksum = self.compute_checksum();
    }

    /// Deterministic CRC32 over the schema-v3 numeric payload (all fields except
    /// the checksum string itself), independent of TOML formatting.
    fn compute_checksum(&self) -> String {
        let mut h = crc32fast::Hasher::new();
        h.update(&PROFILE_VERSION.to_le_bytes());
        h.update(&(FEATURE_BINS as u32).to_le_bytes());
        h.update(&self.me_count.to_le_bytes());
        h.update(&self.not_me_count.to_le_bytes());
        for v in self
            .me_mean
            .iter()
            .chain(self.not_me_mean.iter())
            .chain(self.me_var.iter())
            .chain(self.not_me_var.iter())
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

    /// Legacy schema-v2 checksum (no per-band variance fields). Kept so v2
    /// profiles still verify before they migrate to v3.
    fn compute_checksum_v2(&self) -> String {
        let mut h = crc32fast::Hasher::new();
        h.update(&2u32.to_le_bytes());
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
        if prepared.me_mean.len() != FEATURE_BINS || prepared.not_me_mean.len() != FEATURE_BINS {
            return Err(anyhow!(
                "cannot save profile with invalid feature vector size (me={}, not_me={}, expected {})",
                prepared.me_mean.len(),
                prepared.not_me_mean.len(),
                FEATURE_BINS
            ));
        }
        if prepared.me_var.len() != FEATURE_BINS {
            prepared.me_var = vec![VARIANCE_PRIOR; FEATURE_BINS];
        }
        if prepared.not_me_var.len() != FEATURE_BINS {
            prepared.not_me_var = vec![VARIANCE_PRIOR; FEATURE_BINS];
        }
        for v in prepared.me_var.iter_mut().chain(prepared.not_me_var.iter_mut()) {
            if !v.is_finite() || *v <= 0.0 {
                *v = VARIANCE_PRIOR;
            } else {
                *v = v.clamp(0.01, 4.0);
            }
        }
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

    /// Enough enrolled frames to gate on voice identity. Below this threshold
    /// the isolator passes audio through (only the adaptive noise floor works),
    /// so a brand-new profile can never pump or distort speech.
    pub fn is_trained(&self) -> bool {
        self.me_count >= MIN_TRAINED_FRAMES && self.me_mean.len() == FEATURE_BINS
    }

    /// Enough frames to compute a meaningful spectral match score.
    pub fn match_ready(&self) -> bool {
        self.me_count >= MIN_MATCH_FRAMES && self.me_mean.len() == FEATURE_BINS
    }

    pub fn summary(&self, path: &Path) -> String {
        let (pmin, pmax) = self.pitch_range();
        let calibration = self.calibration_report();
        format!(
            "Voice profile: {}\n  schema: v{} (feature bins: {}, checksum: {})\n  trained: {}\n  me frames: {}\n  not-me frames: {}\n  pitch mean: {:.1} Hz\n  pitch range: {:.1} - {:.1} Hz\n  bins: {}\n  match variance: me {:.3}, not-me {:.3}\n  {}\n  {}",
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
            self.me_mean.len(),
            mean_variance(&self.me_var),
            mean_variance(&self.not_me_var),
            self.quality().line(),
            calibration
        )
    }

    /// Graduated enrollment quality score (0..=100). It rewards enough `me`
    /// frames, reliable pitch coverage, a strong self match and (when present)
    /// a clear gap to the learned `not-me` reference.
    pub fn quality(&self) -> ProfileQuality {
        let pitch_frames = self.me_pitch_n;
        if !self.match_ready() {
            return ProfileQuality {
                score: 0,
                grade: "untrained",
                self_score: 0.5,
                separation_gap: None,
                pitch_frames,
            };
        }
        let me = self.score_breakdown(
            &self.me_mean,
            Some(self.me_pitch_mean.clamp(1.0, 499.0)),
        );
        let not_me = if self.not_me_count >= 10 && self.not_me_mean.len() == FEATURE_BINS {
            Some(self.score_breakdown(&self.not_me_mean, None).score)
        } else {
            None
        };
        // 35 points for enrollment length, 15 for pitch coverage, 25 for the
        // self match and 25 for separation from the not-me reference.
        let frames_pts = (self.me_count as f32 / 300.0).clamp(0.0, 1.0) * 35.0;
        let pitch_pts = (pitch_frames as f32 / 40.0).clamp(0.0, 1.0) * 15.0;
        let self_pts = me.score.clamp(0.0, 1.0) * 25.0;
        let sep_pts = match not_me {
            Some(n) => ((me.score - n + 0.25) / 0.85).clamp(0.0, 1.0) * 25.0,
            None => 0.0,
        };
        let score = (frames_pts + pitch_pts + self_pts + sep_pts).round().clamp(0.0, 100.0) as u8;
        let grade = match score {
            80..=100 => "excellent",
            60..=79 => "good",
            35..=59 => "fair",
            _ => "weak",
        };
        ProfileQuality {
            score,
            grade,
            self_score: me.score,
            separation_gap: not_me.map(|n| me.score - n),
            pitch_frames,
        }
    }

    /// Human-readable calibration quality summary for `profile-info`/`doctor`.
    pub fn calibration_report(&self) -> String {
        if !self.match_ready() {
            return format!(
                "calibration: untrained (needs at least {} me frames; isolation passes audio through until then)",
                MIN_MATCH_FRAMES
            );
        }
        let me = self.score_breakdown(&self.me_mean, Some(self.me_pitch_mean.max(1.0).min(499.0) as f32));
        let not_me = if self.not_me_count >= 10 {
            Some(self.score_breakdown(&self.not_me_mean, None))
        } else {
            None
        };
        let status = match not_me {
            Some(n) if me.score >= 0.6 && n.score <= 0.35 => "well separated",
            Some(n) if me.score > n.score => "separated (label more audio to sharpen)",
            Some(_) => "weak separation (label more not-me audio or re-enroll)",
            None if me.score >= 0.6 => "ok (label lookalike voices/TV as not-me for sharper rejection)",
            None => "weak (re-enroll louder/cleaner)",
        };
        format!(
            "calibration: {} (self-match {:.2}{}, pitch frames {})",
            status,
            me.score,
            not_me
                .map(|n| format!(", not-me reference {:.2}, gap {:+.2}", n.score, me.score - n.score))
                .unwrap_or_default(),
            self.me_pitch_n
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

    /// Update profile with a feature frame labeled as me / not-me. Tracks the
    /// per-band running variance as well as the mean so distance scoring is
    /// calibrated to the enrolled speaker's own variability.
    pub fn update(&mut self, features: &[f32], pitch_hz: Option<f32>, is_me: bool) {
        if features.len() != self.me_mean.len() || features.iter().any(|v| !v.is_finite()) {
            return;
        }
        if self.me_var.len() != FEATURE_BINS {
            self.me_var = vec![VARIANCE_PRIOR; FEATURE_BINS];
        }
        if self.not_me_var.len() != FEATURE_BINS {
            self.not_me_var = vec![VARIANCE_PRIOR; FEATURE_BINS];
        }
        let (mean, var, count) = if is_me {
            (&mut self.me_mean, &mut self.me_var, &mut self.me_count)
        } else {
            (&mut self.not_me_mean, &mut self.not_me_var, &mut self.not_me_count)
        };
        *count += 1;
        let n = *count as f32;
        // Exponential-ish moving mean after warmup for adaptability.
        let alpha = if n < 200.0 { 1.0 / n } else { 0.005 };
        for ((m, v), &x) in mean.iter_mut().zip(var.iter_mut()).zip(features.iter()) {
            let old = *m;
            let dev = x - old;
            *m = old + alpha * (x - old);
            *v = ((1.0 - alpha) * *v + alpha * dev * dev).clamp(0.01, 4.0);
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

    /// Detailed voice-match breakdown (used by scoring, diagnostics and tests).
    pub fn score_breakdown(&self, features: &[f32], pitch_hz: Option<f32>) -> MatchBreakdown {
        if features.len() != FEATURE_BINS || features.iter().any(|v| !v.is_finite()) {
            return MatchBreakdown {
                score: 0.0,
                spectral: 0.0,
                pitch_factor: 1.0,
                distance_me: f32::INFINITY,
                distance_not_me: None,
                ready: false,
            };
        }
        if !self.match_ready() {
            return MatchBreakdown {
                score: 0.5,
                spectral: 0.5,
                pitch_factor: 1.0,
                distance_me: 0.0,
                distance_not_me: None,
                ready: false,
            };
        }
        let d_me = rms_distance(features, &self.me_mean);
        let sigma_me = variance_sigma(&self.me_var);
        let x_me = d_me / sigma_me;
        let not_ready = self.not_me_count >= 10 && self.not_me_mean.len() == FEATURE_BINS;
        let (spectral, d_not) = if not_ready {
            let d_not = rms_distance(features, &self.not_me_mean);
            let sigma_not = variance_sigma(&self.not_me_var);
            let x_not = d_not / sigma_not;
            // Two independent conditions must hold when a not-me reference
            // exists: the frame must still fit the enrolled "me" distribution
            // (me_fit), and it must be clearly closer to "me" than to "not me"
            // (relative). Using their product keeps own-voice frames high (~0.8+)
            // while another voice/TV, which is nearly as close to the "me"
            // centroid as own speech is (x_me ~= 1.1 vs ~0.9) but closer to the
            // not-me centroid, drops sharply instead of only using the tiny
            // standardized-distance difference between the two centroids.
            let me_fit = sigmoid((1.5 - x_me) / 0.24);
            let relative = sigmoid((x_not - x_me + 0.05) * 8.0);
            let spectral = me_fit * relative;
            (spectral, Some(d_not))
        } else {
            // Only "me" data: own frames sit near x ~= 0.85; fade out crossing
            // ~1.5 (other voices and noise land further out).
            let spectral = sigmoid((1.5 - x_me) / 0.24);
            (spectral, None)
        };
        let spectral = spectral.clamp(0.0, 1.0);

        // Pitch is a strong gate when the enrolled range is reliable: an
        // out-of-range fundamental (another person, TV voice, hum) is rejected
        // even when the spectral shape looks similar. Unknown pitch stays
        // neutral but no longer almost-permissive.
        let pitch_factor = match pitch_hz {
            Some(p) if p.is_finite() && p > 50.0 && p < 500.0 && self.me_pitch_n >= 10 => {
                let (min, max) = self.pitch_range();
                if p >= min && p <= max {
                    1.0
                } else {
                    let dist = if p < min { min - p } else { p - max };
                    0.06 + 0.94 * (-dist / 22.0).exp()
                }
            }
            Some(p) if p.is_finite() && p > 50.0 && p < 500.0 => 1.0,
            // No reliable pitch: stay fairly permissive here. Noise rejection is
            // handled by the VAD/flatness/noise floor; unvoiced parts of the
            // user's own speech (fricatives, stops) must not be suppressed just
            // because no fundamental was detected.
            _ if self.me_pitch_n >= 10 => 0.80,
            _ => 1.0,
        };
        let score = (spectral * pitch_factor).clamp(0.0, 1.0);
        MatchBreakdown {
            score,
            spectral,
            pitch_factor,
            distance_me: d_me,
            distance_not_me: d_not,
            ready: true,
        }
    }

    /// Score how likely a frame is the enrolled user (0..1).
    #[allow(dead_code)] // convenience wrapper used by tests and external callers
    pub fn score(&self, features: &[f32], pitch_hz: Option<f32>) -> f32 {
        self.score_breakdown(features, pitch_hz).score
    }

    /// Per-band spectral likeness (0..1) for the isolation mask. Bands that are
    /// far from the enrolled distribution (or closer to the learned not-me
    /// distribution) score low, so competing sound in those bands is ducked
    /// even when part of the frame matches the user. Writes FEATURE_BINS values.
    pub fn band_likeness(&self, features: &[f32], out: &mut [f32; FEATURE_BINS]) {
        if !self.match_ready() || features.len() != FEATURE_BINS {
            out.fill(1.0);
            return;
        }
        let not_ready = self.not_me_count >= 10 && self.not_me_mean.len() == FEATURE_BINS;
        for b in 0..FEATURE_BINS {
            let f = features[b];
            if !f.is_finite() {
                out[b] = 1.0;
                continue;
            }
            let var_me = self.me_var.get(b).copied().unwrap_or(VARIANCE_PRIOR).clamp(0.04, 4.0);
            let z_me = (f - self.me_mean[b]) / var_me.sqrt();
            let like = if not_ready {
                let var_not = self
                    .not_me_var
                    .get(b)
                    .copied()
                    .unwrap_or(VARIANCE_PRIOR)
                    .clamp(0.04, 4.0);
                let z_not = (f - self.not_me_mean[b]) / var_not.sqrt();
                // Positive log-likelihood ratio = closer to the not-me band
                // distribution. Own-voice bands sit positive (~0.2) and must
                // stay mostly open (~0.7-0.8), while not-me/TV bands stay low.
                let llr = 0.5 * (z_not * z_not - z_me * z_me);
                sigmoid((llr + 0.2) * 3.0)
            } else {
                // Soft falloff: within ~1 sigma stays high, 3 sigma is low.
                (-0.22 * z_me * z_me).exp()
            };
            out[b] = like.clamp(0.0, 1.0);
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn learn_from_wav(&mut self, path: &Path, is_me: bool) -> Result<()> {
        self.learn_from_wav_with_config(path, is_me, &crate::config::Config::default())
    }

    /// Label a WAV file using the configured FFT geometry, so labeled frames
    /// match the features the live processor extracts.
    pub fn learn_from_wav_with_config(
        &mut self,
        path: &Path,
        is_me: bool,
        cfg: &crate::config::Config,
    ) -> Result<()> {
        let (mono, sample_rate) = read_wav_mono(path)?;
        // Use the exact same feature extraction path as live processing (FFT + log bands).
        let mut proc = Processor::new(cfg.clone(), self.clone());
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
    if spec.channels == 0 || spec.channels > 32 {
        return Err(anyhow!(
            "WAV {} has an unsupported channel count ({})",
            path.display(),
            spec.channels
        ));
    }
    match spec.sample_format {
        hound::SampleFormat::Float if spec.bits_per_sample != 32 => {
            return Err(anyhow!(
                "WAV {} uses unsupported {}-bit float samples (only 32-bit float is supported)",
                path.display(),
                spec.bits_per_sample
            ));
        }
        hound::SampleFormat::Int
            if !matches!(spec.bits_per_sample, 8 | 16 | 24 | 32) =>
        {
            return Err(anyhow!(
                "WAV {} uses unsupported {}-bit integer samples (8, 16, 24 or 32-bit supported)",
                path.display(),
                spec.bits_per_sample
            ));
        }
        _ => {}
    }
    let mut samples: Vec<f32> = Vec::new();
    match spec.sample_format {
        hound::SampleFormat::Float => {
            for s in reader.samples::<f32>() {
                let s = s.with_context(|| format!("failed to decode WAV sample in {}", path.display()))?;
                // Float WAV files may contain NaN/Inf; sanitize on read so one
                // corrupt sample can never poison feature extraction or scoring.
                samples.push(if s.is_finite() { s } else { 0.0 });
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

/// Write mono f32 samples as a 16-bit PCM WAV atomically: encode to a unique
/// sibling temp file, then rename over the destination so a crash or full disk
/// never leaves a truncated output file in place.
pub fn write_wav_mono(path: &Path, sample_rate: u32, samples: &[f32]) -> Result<()> {
    if sample_rate == 0 || sample_rate > 768_000 {
        return Err(anyhow!("invalid WAV sample rate: {}", sample_rate));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create folder {}", parent.display()))?;
        }
    }
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output.wav".to_string());
    let mut tmp = None;
    for attempt in 0..16u32 {
        let candidate = path.with_file_name(format!(
            ".{}.{}.{}.tmp",
            file_name,
            std::process::id(),
            attempt
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                tmp = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(e).with_context(|| {
                    format!("failed to create temp WAV beside {}", path.display())
                })
            }
        }
    }
    let (tmp_path, file) = tmp.ok_or_else(|| {
        anyhow!("failed to create a unique temp WAV beside {}", path.display())
    })?;
    let encode = (|| -> Result<()> {
        let mut writer = hound::WavWriter::new(std::io::BufWriter::new(file), spec)
            .with_context(|| format!("failed to create WAV {}", path.display()))?;
        for &s in samples {
            let s = if s.is_finite() { s } else { 0.0 };
            let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            writer.write_sample(v)?;
        }
        writer.finalize()?;
        Ok(())
    })();
    if let Err(e) = encode {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    let mut rename_err = None;
    for _ in 0..10 {
        match std::fs::rename(&tmp_path, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                rename_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp_path);
    Err(rename_err
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow!("failed to replace {}", path.display())))
    .with_context(|| format!("failed to atomically write WAV {}", path.display()))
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
///
/// Each log-spaced band holds its mean power in dB. Silent bands are floored
/// relative to the loudest band of the same frame (`FEATURE_FLOOR_DB`), not at
/// an absolute 1e-12: the old absolute floor turned every sound into a nearly
/// identical one-hot vector, which made cosine similarity useless for telling
/// voices apart. The result is mean-centered and scaled to unit variance.
pub fn compute_features_from_spectrum(mags: &[f32], sample_rate: u32, out: &mut [f32]) {
    out.fill(0.0);
    let n_bins = mags.len();
    if n_bins == 0 || out.is_empty() { return; }
    let nyquist = (sample_rate as f32 / 2.0).max(1.0);
    let min_hz = 60.0f32;
    let max_hz = nyquist.min(8000.0).max(min_hz * 1.01);
    let mut energies = [0.0f32; FEATURE_BINS];
    for (b, energy) in energies.iter_mut().enumerate() {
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
            let mm = if m.is_finite() { *m } else { 0.0 };
            sum += mm * mm;
            count += 1;
        }
        *energy = if count > 0 { sum / count as f32 } else { 0.0 };
    }
    let peak = energies.iter().copied().fold(0.0f32, f32::max);
    let floor_lin = (peak * 10.0f32.powf(-FEATURE_FLOOR_DB / 10.0)).max(1e-14);
    for (outv, &e) in out.iter_mut().zip(energies.iter()) {
        *outv = e.max(floor_lin).ln();
    }
    // Normalize over the active spectral envelope only (bands within 25 dB of
    // the frame peak). Background noise fills the quiet bands; letting those
    // bands drive the mean/variance made the same voice look different in a
    // noisy room. Quiet bands collapse to a fixed low value instead.
    const ACTIVE_DB: f32 = 25.0;
    let active_lin = peak * 10.0f32.powf(-ACTIVE_DB / 10.0);
    let mut sum = 0.0f32;
    let mut count = 0usize;
    for (i, &e) in energies.iter().enumerate() {
        if e >= active_lin {
            sum += out[i];
            count += 1;
        }
    }
    if count >= 4 {
        let mean = sum / count as f32;
        let mut var = 0.0f32;
        for (i, &e) in energies.iter().enumerate() {
            if e >= active_lin {
                let d = (out[i] - mean) / 1.0;
                var += d * d;
            }
        }
        let std = (var / count as f32).sqrt().max(0.15);
        for (i, &e) in energies.iter().enumerate() {
            if e >= active_lin {
                out[i] = (out[i] - mean) / std;
            } else {
                out[i] = -1.5;
            }
        }
    } else {
        normalize_vec(out);
    }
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

    // Unbiased energy-normalized autocorrelation: each lag is divided by the
    // geometric mean of the two overlapping segment energies, so long-lag
    // correlations are not penalized just because fewer samples overlap.
    // Segment energies are updated incrementally (O(n) setup, O(1) per lag).
    let total_energy = energy;
    let mut e0 = total_energy; // sum_{j=0}^{n-min_lag-1} x[j]^2
    for &v in &buf[n - min_lag..n] {
        e0 -= v * v;
    }
    let mut prefix = 0.0f32; // sum_{j=0}^{min_lag-1} x[j]^2
    for &v in &buf[..min_lag] {
        prefix += v * v;
    }
    for lag in min_lag..=max_lag {
        let mut corr = 0.0f32;
        let mut j = 0usize;
        while j + lag < n {
            corr += buf[j] * buf[j + lag];
            j += 1;
        }
        let e1 = (total_energy - prefix).max(0.0);
        let norm = corr / ((e0.max(1e-12) * e1.max(1e-12)).sqrt());
        correlations[lag] = norm;
        if lag < max_lag {
            let leaving = buf[n - lag - 1];
            e0 -= leaving * leaving;
            let entering = buf[lag];
            prefix += entering * entering;
        }
    }

    // Pick the strongest local peak, then prefer the smallest lag that is a
    // local peak within 90% of it. Autocorrelation repeats at multiples of the
    // true period, so this avoids octave-down (subharmonic) errors.
    let mut best_lag = 0usize;
    let mut best_corr = 0.0f32;
    for lag in min_lag..=max_lag {
        let c = correlations[lag];
        if c > best_corr {
            best_corr = c;
            best_lag = lag;
        }
    }
    if best_corr < 0.35 || best_lag == 0 {
        return None;
    }
    // Prefer the smallest lag that is a local peak within 90% of the strongest
    // one, so a repeated peak at twice the period (octave-down error) is not
    // chosen over the true fundamental.
    let threshold = best_corr * 0.9;
    for lag in min_lag..=best_lag {
        let c = correlations[lag];
        let left = if lag > min_lag { correlations[lag - 1] } else { f32::NEG_INFINITY };
        let right = if lag < max_lag { correlations[lag + 1] } else { f32::NEG_INFINITY };
        if c >= threshold && c >= left && c >= right {
            best_lag = lag;
            break;
        }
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

    #[test]
    fn wav_reads_24_bit_and_32_bit_pcm() {
        use hound::{WavSpec, WavWriter};
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        for (bits, values, expected) in [
            (24u16, vec![0i32, 1 << 22, -(1 << 23), (1 << 23) - 1], vec![0.0f32, 0.5, -1.0, 0.999_999_9]),
            (32u16, vec![0i32, 1 << 30, i32::MIN, i32::MAX], vec![0.0f32, 0.5, -1.0, 1.0]),
        ] {
            let path = dir.join(format!("mu_test_{pid}_{bits}bit.wav"));
            let spec = WavSpec {
                channels: 2,
                sample_rate: 32000,
                bits_per_sample: bits,
                sample_format: hound::SampleFormat::Int,
            };
            {
                let mut w = WavWriter::create(&path, spec).unwrap();
                for &v in &values {
                    // Left channel carries the value, right channel is silent;
                    // read_wav_mono downmixes the pair to v / 2.
                    w.write_sample(v).unwrap();
                    w.write_sample(0i32).unwrap();
                }
                w.finalize().unwrap();
            }
            let (samples, rate) = read_wav_mono(&path).unwrap();
            let _ = std::fs::remove_file(&path);
            assert_eq!(rate, 32000, "{bits}-bit rate");
            assert_eq!(samples.len(), values.len(), "{bits}-bit length");
            for ((got, want), raw) in samples.iter().zip(expected.iter()).zip(values.iter()) {
                let want = want / 2.0;
                assert!(
                    (got - want).abs() < 1e-4,
                    "{bits}-bit sample {raw}: got {got}, want {want}"
                );
            }
        }
    }

    #[test]
    fn wav_sanitizes_non_finite_float_samples() {
        use hound::{WavSpec, WavWriter};
        let path = std::env::temp_dir().join(format!("mu_test_{}_nan.wav", std::process::id()));
        let spec = WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        {
            let mut w = WavWriter::create(&path, spec).unwrap();
            for v in [0.25f32, f32::NAN, f32::INFINITY, -0.5] {
                w.write_sample(v).unwrap();
            }
            w.finalize().unwrap();
        }
        let (samples, _) = read_wav_mono(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(samples.len(), 4);
        assert!(samples.iter().all(|s| s.is_finite()));
        assert!((samples[0] - 0.25).abs() < 1e-6);
        assert_eq!(samples[1], 0.0);
        assert_eq!(samples[2], 0.0);
        assert!((samples[3] + 0.5).abs() < 1e-6);
    }

    #[test]
    fn not_me_labels_keep_own_voice_high_and_reject_other_voice() {
        use crate::dsp::Processor;
        let dir = Path::new("fixtures");
        let (own, rate) = read_wav_mono(&dir.join("speech-a-room-clean.wav")).unwrap();
        let (other, other_rate) = read_wav_mono(&dir.join("speech-b-tv-clean.wav")).unwrap();
        assert_eq!(rate, other_rate);
        let cfg = crate::config::Config::default();
        let mut proc = Processor::new(cfg.clone(), VoiceProfile::default());
        let fft = proc.fft_len();
        let hop = proc.hop();
        let mut i = 0usize;
        while i + fft <= own.len() {
            proc.learn_frame(&own[i..i + fft], rate, true);
            i += hop;
        }
        let mut j = 0usize;
        while j + fft <= other.len() {
            proc.learn_frame(&other[j..j + fft], rate, false);
            j += hop;
        }
        let profile = proc.profile.clone();
        assert!(profile.not_me_count >= 10, "need not-me labels for this test");
        let run = |samples: &[f32]| -> (Vec<f32>, Vec<f32>) {
            let mut proc = Processor::new(cfg.clone(), profile.clone());
            let mut scores = Vec::new();
            let mut likeness = Vec::new();
            let mut k = 0usize;
            let mut likeness_buf = [0.0f32; FEATURE_BINS];
            while k + fft <= samples.len() {
                if let Some((feat, pitch)) = proc.extract_learning_frame(&samples[k..k + fft], rate) {
                    scores.push(profile.score_breakdown(&feat, pitch).score);
                    profile.band_likeness(&feat, &mut likeness_buf);
                    likeness.push(likeness_buf.iter().sum::<f32>() / FEATURE_BINS as f32);
                }
                k += hop;
            }
            (scores, likeness)
        };
        let median = |v: &[f32]| {
            let mut s = v.to_vec();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap());
            s[s.len() / 2]
        };
        let (own_scores, own_likeness) = run(&own);
        let (other_scores, other_likeness) = run(&other);
        assert!(own_scores.len() >= 50 && other_scores.len() >= 50);
        let own_med = median(&own_scores);
        let other_med = median(&other_scores);
        assert!(
            own_med >= 0.75,
            "one not-me label must not collapse own-voice score: median {own_med:.3}"
        );
        assert!(
            other_med <= 0.25,
            "other voice should stay rejected: median {other_med:.3}"
        );
        assert!(
            own_med - other_med >= 0.5,
            "own {own_med:.3} vs other {other_med:.3} must stay well separated"
        );
        let own_like = own_likeness.iter().sum::<f32>() / own_likeness.len() as f32;
        let other_like = other_likeness.iter().sum::<f32>() / other_likeness.len() as f32;
        assert!(
            own_like >= 0.6 && own_like > other_like,
            "band likeness: own {own_like:.3} must stay open and beat other {other_like:.3}"
        );
    }

    #[test]
    fn profile_quality_rewards_frames_pitch_and_not_me_reference() {
        let untrained = VoiceProfile::default();
        let q = untrained.quality();
        assert_eq!(q.score, 0);
        assert_eq!(q.grade, "untrained");
        assert!(untrained.summary(Path::new("p.toml")).contains("quality: 0/100 (untrained)"));

        let mut proc = Processor::new(crate::config::Config::default(), VoiceProfile::default());
        let me = sine(160.0, 48000, 1024, 0.25);
        for _ in 0..80 {
            proc.learn_frame(&me, 48000, true);
        }
        let only_me = proc.profile.quality();
        assert!(only_me.score >= 45, "me-only quality {}", only_me.score);
        assert!(only_me.separation_gap.is_none());
        assert!(only_me.pitch_frames > 0);

        let not_me = sine(320.0, 48000, 1024, 0.25);
        for _ in 0..40 {
            proc.learn_frame(&not_me, 48000, false);
        }
        let with_ref = proc.profile.quality();
        assert!(
            with_ref.score >= only_me.score && with_ref.separation_gap.is_some(),
            "not-me reference should add quality: {:?} vs {:?}",
            with_ref, only_me
        );
        assert!(proc.profile.calibration_report().contains("pitch frames"));
    }
}
