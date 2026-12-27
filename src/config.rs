use anyhow::{anyhow, Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::Cli;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Extra gain in dB applied after processing.
    pub gain_db: f32,
    /// Target output RMS in dBFS for auto-leveling.
    pub target_dbfs: f32,
    /// Enable auto-leveling (AGC).
    pub auto_level: bool,
    /// Isolation strength 0..1. Higher = more aggressive suppression of non-matching audio.
    pub isolation: f32,
    /// Stereo presence enhancement.
    pub presence: bool,
    /// Presence widening / spatial strength 0..1 (default 0.7).
    pub presence_strength: f32,
    /// Interaural time difference for the front-facing stereo image, in microseconds (0..60).
    pub spatial_itd_us: f32,
    /// Noise gate floor in dBFS (frames below this are strongly attenuated).
    pub noise_floor_dbfs: f32,
    /// Maximum auto-level gain in dB.
    pub max_agc_gain_db: f32,
    /// Peak ceiling in dBFS for the output brickwall limiter.
    pub limiter_dbfs: f32,
    /// Optional persistent input device substring.
    pub input: Option<String>,
    /// Optional persistent output device substring.
    pub output: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            target_dbfs: -16.0,
            auto_level: true,
            isolation: 0.92,
            noise_floor_dbfs: -55.0,
            max_agc_gain_db: 36.0,
            presence: true,
            presence_strength: 0.7,
            spatial_itd_us: 20.0,
            limiter_dbfs: -0.5,
            input: None,
            output: None,
        }
    }
}

impl Config {
    /// Load persistent settings from TOML; missing files fall back to defaults.
    pub fn load(path: &Path) -> Result<Self> {
        let mut cfg = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("failed to parse settings {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e).with_context(|| format!("failed to read settings {}", path.display())),
        };
        cfg.sanitize();
        Ok(cfg)
    }

    /// Clamp or replace non-finite values so hand-edited/partial TOML can never
    /// poison the DSP with NaN/inf or out-of-range parameters.
    pub fn sanitize(&mut self) {
        let defaults = Self::default();
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        self.gain_db = finite(self.gain_db, defaults.gain_db).clamp(-120.0, 120.0);
        self.target_dbfs = finite(self.target_dbfs, defaults.target_dbfs).clamp(-60.0, 0.0);
        self.isolation = finite(self.isolation, defaults.isolation).clamp(0.0, 1.0);
        self.presence_strength = finite(self.presence_strength, defaults.presence_strength).clamp(0.0, 1.0);
        self.spatial_itd_us = finite(self.spatial_itd_us, defaults.spatial_itd_us).clamp(0.0, 60.0);
        self.noise_floor_dbfs = finite(self.noise_floor_dbfs, defaults.noise_floor_dbfs).clamp(-100.0, -10.0);
        self.max_agc_gain_db = finite(self.max_agc_gain_db, defaults.max_agc_gain_db).clamp(0.0, 60.0);
        self.limiter_dbfs = finite(self.limiter_dbfs, defaults.limiter_dbfs).clamp(-60.0, -0.1);
        if self.input.as_deref().map(str::trim).unwrap_or("").is_empty() {
            self.input = None;
        }
        if self.output.as_deref().map(str::trim).unwrap_or("").is_empty() {
            self.output = None;
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).context("failed to serialize settings")?;
        write_atomic(path, &text)
    }

    /// Override loaded settings with explicitly supplied CLI flags.
    /// Unspecified options keep values from `settings.toml` (or defaults).
    pub fn apply_cli(&mut self, cli: &Cli) {
        if let Some(v) = cli.gain_db {
            if v.is_finite() {
                self.gain_db = v.clamp(-120.0, 120.0);
            }
        }
        if let Some(v) = cli.target_dbfs {
            if v.is_finite() {
                self.target_dbfs = v.clamp(-60.0, 0.0);
            }
        }
        if let Some(v) = cli.isolation {
            if v.is_finite() {
                self.isolation = v.clamp(0.0, 1.0);
            }
        }
        if cli.auto_level {
            self.auto_level = true;
        } else if cli.no_auto_level {
            self.auto_level = false;
        }
        if cli.presence {
            self.presence = true;
        } else if cli.no_presence {
            self.presence = false;
        }
        if let Some(v) = cli.presence_strength {
            if v.is_finite() {
                self.presence_strength = v.clamp(0.0, 1.0);
            }
        }
        if let Some(v) = cli.spatial_itd_us {
            if v.is_finite() {
                self.spatial_itd_us = v.clamp(0.0, 60.0);
            }
        }
        if let Some(v) = cli.limiter_dbfs {
            if v.is_finite() {
                self.limiter_dbfs = v.clamp(-60.0, -0.1);
            }
        }
        if let Some(v) = &cli.input {
            // Empty string clears a persisted device choice.
            self.input = if v.is_empty() { None } else { Some(v.clone()) };
        }
        if let Some(v) = &cli.output {
            self.output = if v.is_empty() { None } else { Some(v.clone()) };
        }
    }
}

/// Write via a temp file + rename so a crash or concurrent reader never sees a
/// half-written file (falls back to a direct write if rename is blocked).
pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).with_context(|| format!("failed to write {}", tmp.display()))?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
            std::fs::write(path, text).with_context(|| format!("failed to write {}", path.display()))?;
            Ok(())
        }
    }
}

/// Settings live next to the voice profile (`settings.toml`).
pub fn settings_path(profile_path: &Path) -> PathBuf {
    profile_path.with_file_name("settings.toml")
}

/// Per-run IPC auth token lives beside the settings/profile (`ipc.token`).
pub fn ipc_token_path(profile_path: &Path) -> PathBuf {
    profile_path.with_file_name("ipc.token")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_clamps_and_replaces_non_finite_values() {
        let mut cfg = Config {
            gain_db: f32::NAN,
            target_dbfs: 20.0,
            isolation: f32::INFINITY,
            presence_strength: -1.0,
            spatial_itd_us: 999.0,
            noise_floor_dbfs: -200.0,
            max_agc_gain_db: 100.0,
            limiter_dbfs: 3.0,
            input: Some("   ".into()),
            output: Some("CABLE Input".into()),
            ..Config::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.gain_db, 0.0);
        assert_eq!(cfg.target_dbfs, 0.0);
        assert_eq!(cfg.isolation, 0.92);
        assert_eq!(cfg.presence_strength, 0.0);
        assert_eq!(cfg.spatial_itd_us, 60.0);
        assert_eq!(cfg.noise_floor_dbfs, -100.0);
        assert_eq!(cfg.max_agc_gain_db, 60.0);
        assert_eq!(cfg.limiter_dbfs, -0.1);
        assert_eq!(cfg.input, None);
        assert_eq!(cfg.output.as_deref(), Some("CABLE Input"));
    }
}

pub fn resolve_profile_path(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p);
    }
    let dirs = ProjectDirs::from("dev", "Microphone Utilities", "Microphone Utilities")
        .ok_or_else(|| anyhow!("could not resolve config directory"))?;
    let dir = dirs.config_dir();
    std::fs::create_dir_all(dir)?;
    Ok(dir.join("profile.toml"))
}
