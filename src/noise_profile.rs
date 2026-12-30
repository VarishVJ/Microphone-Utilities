//! Persisted adaptive noise-floor snapshots keyed by input device.
//!
//! Learned per-band noise power is stored in `noise_profiles.toml` beside the
//! active profile/settings so a known room/microphone starts with a useful noise
//! floor and can be switched along with `--input`.

use crate::config::{noise_profiles_path, write_atomic};
use crate::dsp::NOISE_BANDS;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const STORE_VERSION: u32 = 1;
const MAX_DEVICES: usize = 64;
/// Serializes in-process read-modify-write saves (audio supervisor device
/// switch vs. control-loop periodic save / exit save / IPC noise reset).
static STORE_LOCK: parking_lot::Mutex<()> = parking_lot::const_mutex(());

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct DeviceNoiseProfile {
    /// Learned per-band noise power (linear, arbitrary units matching the DSP bands).
    #[serde(default)]
    pub bands: Vec<f32>,
    /// Broadband noise EMA in dBFS as reported by `Processor::noise_snapshot`.
    #[serde(default)]
    pub noise_ema_dbfs: f32,
    /// Unix time of the last persisted update.
    #[serde(default)]
    pub updated_at: u64,
}

impl DeviceNoiseProfile {
    pub fn sanitize(&mut self) {
        if self.bands.len() > NOISE_BANDS {
            self.bands.truncate(NOISE_BANDS);
        }
        if self.bands.len() < NOISE_BANDS {
            self.bands.resize(NOISE_BANDS, 0.0);
        }
        for b in &mut self.bands {
            if !b.is_finite() || *b < 0.0 {
                *b = 0.0;
            }
        }
        if !self.noise_ema_dbfs.is_finite() {
            self.noise_ema_dbfs = -60.0;
        }
        self.noise_ema_dbfs = self.noise_ema_dbfs.clamp(-120.0, 0.0);
    }

    pub fn has_learned_bands(&self) -> bool {
        self.bands.iter().any(|&v| v > 1e-12)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NoiseProfileStore {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub devices: BTreeMap<String, DeviceNoiseProfile>,
}

impl NoiseProfileStore {
    pub fn load(path: &Path) -> Result<Self> {
        let mut store = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("failed to parse noise profiles {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                return Err(e).with_context(|| {
                    format!("failed to read noise profiles {}", path.display())
                })
            }
        };
        store.sanitize();
        Ok(store)
    }

    pub fn sanitize(&mut self) {
        self.version = STORE_VERSION;
        // Drop entries with invalid/blank keys and clamp every value.
        let keys: Vec<String> = self.devices.keys().cloned().collect();
        for key in keys {
            if key.trim().is_empty() {
                self.devices.remove(&key);
                continue;
            }
            if let Some(entry) = self.devices.get_mut(&key) {
                entry.sanitize();
                if !entry.has_learned_bands() {
                    // Keep nothing useful for an all-zero snapshot.
                    self.devices.remove(&key);
                }
            }
        }
        self.prune_to_limit();
    }

    /// Drop the oldest snapshots by `updated_at` (lexicographic tie-break) so a
    /// newly added device is never evicted just because its name sorts first.
    fn prune_to_limit(&mut self) {
        while self.devices.len() > MAX_DEVICES {
            let oldest = self
                .devices
                .iter()
                .min_by(|(ka, a), (kb, b)| (a.updated_at, ka.as_str()).cmp(&(b.updated_at, kb.as_str())))
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    self.devices.remove(&key);
                }
                None => break,
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut clean = self.clone();
        clean.sanitize();
        let text = toml::to_string_pretty(&clean).context("failed to serialize noise profiles")?;
        write_atomic(path, &text)
    }

    pub fn get(&self, device_key: &str) -> Option<&DeviceNoiseProfile> {
        self.devices.get(device_key)
    }

    pub fn set_device(&mut self, device_key: &str, mut entry: DeviceNoiseProfile) {
        if device_key.trim().is_empty() {
            self.devices.remove(device_key);
            self.version = STORE_VERSION;
            return;
        }
        entry.sanitize();
        if entry.has_learned_bands() {
            self.devices.insert(device_key.to_string(), entry);
            self.prune_to_limit();
        } else {
            self.devices.remove(device_key);
        }
        self.version = STORE_VERSION;
    }
}

/// Stable key for the configured input selector (`<default>` when none is set).
pub fn device_key(configured_input: Option<&str>) -> String {
    configured_input
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("<default>")
        .to_string()
}

/// Load a persisted snapshot for one configured input device, if present.
pub fn load_device_entry(profile_path: &Path, device_key: &str) -> Option<DeviceNoiseProfile> {
    let path = noise_profiles_path(profile_path);
    match NoiseProfileStore::load(&path) {
        Ok(store) => store.get(device_key).cloned(),
        Err(e) => {
            eprintln!(
                "[Microphone Utilities] ignoring unreadable noise profiles {}: {:#}",
                path.display(),
                e
            );
            None
        }
    }
}

/// Merge one device snapshot into the store on disk (read-modify-write, atomic).
pub fn save_device_entry(
    profile_path: &Path,
    device_key: &str,
    bands: &[f32],
    noise_ema_dbfs: f32,
    updated_at: u64,
) -> Result<()> {
    let _guard = STORE_LOCK.lock();
    let path = noise_profiles_path(profile_path);
    let mut store = NoiseProfileStore::load(&path)?;
    store.set_device(
        device_key,
        DeviceNoiseProfile {
            bands: bands.to_vec(),
            noise_ema_dbfs,
            updated_at,
        },
    );
    store.save(&path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mu_noise_profile_test_{}_{}_{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn store_round_trips_and_sanitizes_entries() {
        let dir = temp_dir("roundtrip");
        let profile = dir.join("profile.toml");
        let mut bands = vec![0.0f32; NOISE_BANDS];
        bands[0] = 0.25;
        bands[5] = 0.5;
        save_device_entry(&profile, "Steam Streaming Microphone", &bands, -42.5, 1234).unwrap();
        save_device_entry(&profile, "<default>", &bands, -33.0, 5678).unwrap();

        let store = NoiseProfileStore::load(&noise_profiles_path(&profile)).unwrap();
        let entry = store.get("Steam Streaming Microphone").unwrap();
        assert_eq!(entry.bands.len(), NOISE_BANDS);
        assert!((entry.bands[0] - 0.25).abs() < 1e-6);
        assert!((entry.noise_ema_dbfs + 42.5).abs() < 1e-6);
        let default_entry = load_device_entry(&profile, "<default>").unwrap();
        assert!((default_entry.noise_ema_dbfs + 33.0).abs() < 1e-6);

        // Empty/cleared snapshots remove the device entry instead of storing zeros.
        save_device_entry(&profile, "Steam Streaming Microphone", &vec![0.0; NOISE_BANDS], -60.0, 9999)
            .unwrap();
        let store = NoiseProfileStore::load(&noise_profiles_path(&profile)).unwrap();
        assert!(store.get("Steam Streaming Microphone").is_none());
        assert!(store.get("<default>").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_rejects_non_finite_and_wrong_length_bands() {
        let mut entry = DeviceNoiseProfile {
            bands: vec![f32::NAN, 0.2, f32::INFINITY],
            noise_ema_dbfs: f32::NAN,
            updated_at: 1,
        };
        entry.sanitize();
        assert_eq!(entry.bands.len(), NOISE_BANDS);
        assert!(entry.bands.iter().all(|v| v.is_finite() && *v >= 0.0));
        assert_eq!(entry.noise_ema_dbfs, -60.0);

        let mut store = NoiseProfileStore::default();
        store.set_device("  ", entry);
        store.sanitize();
        assert!(store.devices.is_empty());
    }

    #[test]
    fn oldest_device_is_evicted_not_the_first_name() {
        let mut store = NoiseProfileStore::default();
        let mut bands = vec![0.0f32; NOISE_BANDS];
        bands[0] = 0.2;
        for i in 0..MAX_DEVICES {
            store.set_device(
                &format!("device-{i:02}"),
                DeviceNoiseProfile {
                    bands: bands.clone(),
                    noise_ema_dbfs: -40.0,
                    updated_at: 100 + i as u64,
                },
            );
        }
        // A new device whose name sorts first must replace the oldest entry.
        store.set_device(
            "AAA New Microphone",
            DeviceNoiseProfile {
                bands: bands.clone(),
                noise_ema_dbfs: -35.0,
                updated_at: 1000,
            },
        );
        assert_eq!(store.devices.len(), MAX_DEVICES);
        assert!(store.get("AAA New Microphone").is_some());
        assert!(store.get("device-00").is_none());
        assert!(store.get("device-01").is_some());
        // Saving sanitizes again and must keep the same newest set.
        let mut store2 = store.clone();
        store2.sanitize();
        assert!(store2.get("AAA New Microphone").is_some());
        assert!(store2.get("device-00").is_none());
    }
}
