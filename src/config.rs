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
            limiter_dbfs: -0.5,
            input: None,
            output: None,
        }
    }
}

impl Config {
    /// Load persistent settings from TOML; missing files fall back to defaults.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("failed to parse settings {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("failed to read settings {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).context("failed to serialize settings")?;
        std::fs::write(path, text).with_context(|| format!("failed to write {}", path.display()))?;
        Ok(())
    }

    /// Override loaded settings with explicitly supplied CLI flags.
    /// Unspecified options keep values from `settings.toml` (or defaults).
    pub fn apply_cli(&mut self, cli: &Cli) {
        if let Some(v) = cli.gain_db {
            self.gain_db = v;
        }
        if let Some(v) = cli.target_dbfs {
            self.target_dbfs = v;
        }
        if let Some(v) = cli.isolation {
            self.isolation = v.clamp(0.0, 1.0);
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
        if let Some(v) = cli.limiter_dbfs {
            self.limiter_dbfs = v.clamp(-60.0, -0.1);
        }
        if let Some(v) = &cli.input {
            self.input = Some(v.clone());
        }
        if let Some(v) = &cli.output {
            self.output = Some(v.clone());
        }
    }
}

/// Settings live next to the voice profile (`settings.toml`).
pub fn settings_path(profile_path: &Path) -> PathBuf {
    profile_path.with_file_name("settings.toml")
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
