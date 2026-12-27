use anyhow::{anyhow, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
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
        }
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
