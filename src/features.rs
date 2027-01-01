//! Modular feature selection, usage tracking and "unused feature" uninstall
//! recommendations.
//!
//! Microphone Utilities ships as one binary, so "installing" a feature means
//! enabling that segment in `features.toml` (beside `profile.toml`) and letting
//! the runtime enforce its gates. Uninstalling disables the segment, applies
//! its side effects (e.g. turns off the matching setting, removes the HKCU
//! auto-start entry) and stops offering it in controls.

use crate::config::{self, Config};
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const STATE_VERSION: u32 = 2;
pub const DAY_SECS: u64 = 86_400;
pub const DEFAULT_INACTIVE_DAYS: u32 = 30;

#[derive(Clone, Copy, Debug)]
pub struct FeatureDef {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Core segments are never offered for uninstall recommendation.
    pub core: bool,
    /// Whether this build/platform can offer the feature at all.
    pub available: bool,
}

/// Catalog in display order.
pub fn catalog() -> Vec<FeatureDef> {
    vec![
        FeatureDef {
            id: "voice-isolation",
            name: "Voice isolation",
            description: "Enrolled pitch/spectral voice profile, isolation gate, enrollment and live me/not-me labeling.",
            core: true,
            available: true,
        },
        FeatureDef {
            id: "auto-level",
            name: "Auto-level (AGC)",
            description: "Automatic dynamic leveling toward the target loudness, holding during silence.",
            core: false,
            available: true,
        },
        FeatureDef {
            id: "stereo-presence",
            name: "Stereo presence",
            description: "Front-facing stereo ITD/ILD widening and 2-5 kHz presence lift from a mono microphone.",
            core: false,
            available: true,
        },
        FeatureDef {
            id: "calibration",
            name: "Calibration HUD",
            description: "Interactive terminal HUD with live voice probability, pitch range and m/n/s/q hotkeys.",
            core: false,
            available: true,
        },
        FeatureDef {
            id: "ipc-control",
            name: "Live IPC control",
            description: "Authenticated local IPC (per-user named pipe, localhost fallback) for `send` commands, scripts and hotkeys, plus status telemetry.",
            core: false,
            available: true,
        },
        FeatureDef {
            id: "offline-processing",
            name: "Offline WAV processing",
            description: "`process in.wav out.wav` single-file cleanup and folder batch processing using the exact same DSP pipeline.",
            core: false,
            available: true,
        },
        FeatureDef {
            id: "tray-ui",
            name: "System tray controls",
            description: "Lightweight tray icon and quick controls. Keeps the app available with low memory when the window is closed to the tray. Only available in builds with `--features tray`.",
            core: false,
            available: cfg!(feature = "tray"),
        },
        FeatureDef {
            id: "autostart",
            name: "Logon auto-start",
            description: "Per-user HKCU Run entry that starts the background processor at Windows logon, with no app window. Choose headless core only or core with a tray icon in Settings.",
            core: false,
            available: cfg!(windows),
        },
        FeatureDef {
            id: "auto-update",
            name: "Automatic updates",
            description: "Checks GitHub Releases for new versions and installs them using the selected timing (immediate, background, on exit, or next launch).",
            core: false,
            available: cfg!(windows),
        },
        FeatureDef {
            id: "neural-isolation",
            name: "Neural voice isolation",
            description: "Compact quantized neural speaker/mask model (`--ml`, `--ml-model`) with automatic fallback to the DSP path.",
            core: false,
            available: cfg!(feature = "ml"),
        },
        FeatureDef {
            id: "neural-vad",
            name: "Neural VAD",
            description: "Dedicated neural voice-activity model (`--neural-vad`, `--vad-model`) for cleaner speech/noise decisions in reverberant rooms.",
            core: false,
            available: cfg!(feature = "ml"),
        },
        FeatureDef {
            id: "echo-cancellation",
            name: "Echo cancellation",
            description: "NLMS acoustic echo canceller (`--aec`) subtracts speaker/loopback leakage when you monitor through speakers.",
            core: false,
            available: true,
        },
        FeatureDef {
            id: "loopback-reference",
            name: "Loopback negative reference",
            description: "Captures Windows speaker output (WASAPI loopback) and learns it as an automatic not-me reference (`--loopback-reference`).",
            core: false,
            available: cfg!(windows),
        },
        FeatureDef {
            id: "debug-capture",
            name: "Diagnostics capture",
            description: "Opt-in, bounded raw + processed WAV snippets for low voice probability (`--record-debug`; bounds via `--debug-max-files` / `--debug-seconds`). Never uploads anything.",
            core: false,
            available: true,
        },
    ]
}

pub fn find(id: &str) -> Option<FeatureDef> {
    catalog().into_iter().find(|f| f.id == id)
}

pub fn available_ids() -> Vec<String> {
    catalog().into_iter().filter(|f| f.available).map(|f| f.id.to_string()).collect()
}

/// `features.toml` lives next to the profile/settings files.
pub fn state_path(profile_path: &Path) -> PathBuf {
    profile_path.with_file_name("features.toml")
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RecommendationSettings {
    /// Master switch. The cancel icon on a recommendation turns this off.
    pub enabled: bool,
    /// Recommend uninstalling a feature after this many unused days.
    pub inactive_days: u32,
    /// Features the user never wants an uninstall recommendation for.
    pub never_recommend: Vec<String>,
}

impl Default for RecommendationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            inactive_days: DEFAULT_INACTIVE_DAYS,
            never_recommend: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FeatureState {
    pub version: u32,
    pub installed: Vec<String>,
    pub installed_at: BTreeMap<String, u64>,
    pub last_used: BTreeMap<String, u64>,
    pub recommendations: RecommendationSettings,
}

impl Default for FeatureState {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            installed: Vec::new(),
            installed_at: BTreeMap::new(),
            last_used: BTreeMap::new(),
            recommendations: RecommendationSettings::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recommendation {
    pub id: String,
    pub name: String,
    pub days_unused: u64,
    pub last_used: u64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GateChanges {
    pub isolation: bool,
    pub auto_level: bool,
    pub presence: bool,
    pub ml: bool,
    pub neural_vad: bool,
    pub aec: bool,
    pub loopback: bool,
}

impl GateChanges {
    pub fn any(self) -> bool {
        self.isolation
            || self.auto_level
            || self.presence
            || self.ml
            || self.neural_vad
            || self.aec
            || self.loopback
    }
}

impl FeatureState {
    /// Fresh state with every available feature installed (backwards-compatible
    /// default for existing users and a normal full installation).
    pub fn default_all(now: u64) -> Self {
        let mut s = Self::default();
        for f in catalog() {
            if f.available {
                s.installed.push(f.id.to_string());
                s.installed_at.insert(f.id.to_string(), now);
                s.last_used.insert(f.id.to_string(), now);
            }
        }
        s
    }

    /// Update from a pre-existing frame: load state, or a fresh full install
    /// when the file does not exist yet.
    pub fn load_or_default(profile_path: &Path, now: u64) -> Result<Self> {
        match Self::read_file(profile_path)? {
            Some(mut s) => {
                s.normalize(now);
                Ok(s)
            }
            None => Ok(Self::default_all(now)),
        }
    }

    /// Like `load_or_default`, but writes the default full state to disk when
    /// missing so usage/recommendation timestamps persist from first launch.
    pub fn load_or_init(profile_path: &Path, now: u64) -> Result<Self> {
        // Serialize with concurrent CLI/UI/daemon feature-state writers. The
        // Windows named mutex is recursive, so callers already holding
        // `lock_state()` are safe.
        let _lock = lock_state();
        match Self::read_file(profile_path)? {
            Some(mut s) => {
                s.normalize(now);
                Ok(s)
            }
            None => {
                let s = Self::default_all(now);
                s.save(profile_path)?;
                Ok(s)
            }
        }
    }

    pub fn read_file(profile_path: &Path) -> Result<Option<Self>> {
        let path = state_path(profile_path);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let s: Self = toml::from_str(&text)
                    .with_context(|| format!("failed to parse feature state {}", path.display()))?;
                if s.version > STATE_VERSION {
                    return Err(anyhow!(
                        "feature state {} uses schema version {}, but this build only supports up to version {}; upgrade Microphone Utilities instead of overwriting it",
                        path.display(),
                        s.version,
                        STATE_VERSION
                    ));
                }
                Ok(Some(s))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("failed to read feature state {}", path.display())),
        }
    }

    pub fn save(&self, profile_path: &Path) -> Result<()> {
        // Preserve unknown top-level keys written by newer builds so an older
        // executable does not drop settings it does not understand.
        let known_text = toml::to_string(self).context("failed to serialize feature state")?;
        let known: toml::Table =
            toml::from_str(&known_text).context("failed to read serialized feature state")?;
        let path = state_path(profile_path);
        let mut merged: toml::Table = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok())
            .unwrap_or_default();
        for (key, value) in known {
            merged.insert(key, value);
        }
        let text = toml::to_string_pretty(&merged).context("failed to serialize feature state")?;
        config::write_atomic(&path, &text)
    }

    /// Drop unknown/unavailable entries, fix timestamp maps, clamp settings.
    pub fn normalize(&mut self, now: u64) {
        // Older states predate several feature modules (auto-update, autostart,
        // tray UI, IPC control, offline processing, calibration, neural/AEC/
        // loopback/debug). Install every available non-core feature for existing
        // users so upgrades keep automatic updates and the full feature set;
        // users can still remove any module afterward.
        if self.version < STATE_VERSION {
            let order = catalog();
            for def in order.iter().filter(|f| f.available && !f.core) {
                if !self.installed.iter().any(|x| x == def.id) {
                    self.installed.push(def.id.to_string());
                    self.installed_at.insert(def.id.to_string(), now);
                    self.last_used.insert(def.id.to_string(), now);
                }
            }
        }
        self.version = STATE_VERSION;
        let order = catalog();
        let avail: Vec<&FeatureDef> = order.iter().filter(|f| f.available).collect();
        self.installed.retain(|id| avail.iter().any(|f| f.id == id));
        self.installed.sort_by_key(|id| order.iter().position(|f| f.id == id).unwrap_or(usize::MAX));
        self.installed.dedup();
        for id in &self.installed {
            let installed = *self.installed_at.entry(id.clone()).or_insert(now);
            self.last_used.entry(id.clone()).or_insert(installed);
        }
        self.installed_at.retain(|id, _| self.installed.contains(id));
        self.last_used.retain(|id, _| self.installed.contains(id));
        self.recommendations.inactive_days =
            self.recommendations.inactive_days.clamp(1, 3650);
        self.recommendations.never_recommend.retain(|id| {
            self.installed.contains(id) && avail.iter().any(|f| f.id == id)
        });
        self.recommendations.never_recommend.sort();
        self.recommendations.never_recommend.dedup();
    }

    pub fn is_installed(&self, id: &str) -> bool {
        self.installed.iter().any(|x| x == id)
    }

    fn validate_ids(ids: &[String]) -> Result<Vec<FeatureDef>> {
        let mut defs = Vec::new();
        for id in ids {
            let id = id.trim();
            let def = find(id).ok_or_else(|| {
                anyhow!(
                    "unknown feature '{}'; available: {}",
                    id,
                    available_ids().join(", ")
                )
            })?;
            if !def.available {
                return Err(anyhow!(
                    "feature '{}' is not available in this build/platform (available: {})",
                    id,
                    available_ids().join(", ")
                ));
            }
            if !defs.iter().any(|d: &FeatureDef| d.id == def.id) {
                defs.push(def);
            }
        }
        Ok(defs)
    }

    /// Mark features installed, starting their recommendation timers now.
    pub fn install(&mut self, ids: &[String], now: u64) -> Result<Vec<String>> {
        let defs = Self::validate_ids(ids)?;
        let mut newly = Vec::new();
        for def in defs {
            if !self.is_installed(def.id) {
                self.installed.push(def.id.to_string());
                newly.push(def.id.to_string());
            }
            self.installed_at.insert(def.id.to_string(), now);
            self.last_used.insert(def.id.to_string(), now);
        }
        self.normalize(now);
        Ok(newly)
    }

    /// Remove features from the installed set. Returns ids that were actually
    /// removed (installing/uninstalling is idempotent for known features).
    pub fn uninstall(&mut self, ids: &[String]) -> Result<Vec<String>> {
        let defs = Self::validate_ids(ids)?;
        let mut removed = Vec::new();
        for def in defs {
            if self.is_installed(def.id) {
                self.installed.retain(|x| x != def.id);
                removed.push(def.id.to_string());
            }
        }
        // Normalize clears visible entries; do it after collecting removals.
        let now = 0;
        self.normalize_keep_removed(now);
        Ok(removed)
    }

    fn normalize_keep_removed(&mut self, now: u64) {
        self.version = STATE_VERSION;
        let order = catalog();
        let avail: Vec<&FeatureDef> = order.iter().filter(|f| f.available).collect();
        self.installed.retain(|id| avail.iter().any(|f| f.id == id));
        self.installed.sort_by_key(|id| order.iter().position(|f| f.id == id).unwrap_or(usize::MAX));
        self.installed.dedup();
        self.installed_at.retain(|id, _| self.installed.contains(id));
        self.last_used.retain(|id, _| self.installed.contains(id));
        self.recommendations.inactive_days =
            self.recommendations.inactive_days.clamp(1, 3650);
        self.recommendations.never_recommend.retain(|id| {
            self.installed.contains(id) && avail.iter().any(|f| f.id == id)
        });
        self.recommendations.never_recommend.sort();
        self.recommendations.never_recommend.dedup();
        let _ = now;
    }

    pub fn mark_used(&mut self, id: &str, now: u64) {
        if self.is_installed(id) {
            self.last_used.insert(id.to_string(), now);
        }
    }

    /// Installed, non-core, not excluded, and unused for at least the
    /// configured threshold. `days_override` lets the CLI preview a threshold.
    pub fn recommendations_with(&self, now: u64, days_override: Option<u32>) -> Vec<Recommendation> {
        if !self.recommendations.enabled {
            return Vec::new();
        }
        let days = days_override
            .unwrap_or(self.recommendations.inactive_days)
            .clamp(1, 3650) as u64;
        let threshold = days.saturating_mul(DAY_SECS);
        let mut out = Vec::new();
        for f in catalog() {
            if !f.available || f.core || !self.is_installed(f.id) {
                continue;
            }
            if self.recommendations.never_recommend.iter().any(|x| x == f.id) {
                continue;
            }
            let last = self
                .last_used
                .get(f.id)
                .copied()
                .or_else(|| self.installed_at.get(f.id).copied())
                .unwrap_or(now);
            let unused = now.saturating_sub(last);
            if unused >= threshold {
                out.push(Recommendation {
                    id: f.id.to_string(),
                    name: f.name.to_string(),
                    days_unused: unused / DAY_SECS,
                    last_used: last,
                });
            }
        }
        // Longest unused first, then catalog order.
        out.sort_by(|a, b| b.days_unused.cmp(&a.days_unused));
        out
    }

    pub fn recommendations(&self, now: u64) -> Vec<Recommendation> {
        self.recommendations_with(now, None)
    }
}

impl std::fmt::Display for FeatureState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} installed", self.installed.len())
    }
}

/// Apply runtime gates so an uninstalled segment can never be active.
pub fn apply_gates(cfg: &mut Config, state: &FeatureState) -> GateChanges {
    let mut changes = GateChanges::default();
    if !state.is_installed("voice-isolation") && cfg.isolation != 0.0 {
        cfg.isolation = 0.0;
        changes.isolation = true;
    }
    if !state.is_installed("auto-level") && cfg.auto_level {
        cfg.auto_level = false;
        changes.auto_level = true;
    }
    if !state.is_installed("stereo-presence") && cfg.presence {
        cfg.presence = false;
        changes.presence = true;
    }
    if !state.is_installed("neural-isolation") && cfg.ml_enabled {
        cfg.ml_enabled = false;
        changes.ml = true;
    }
    if !state.is_installed("neural-vad") && cfg.neural_vad {
        cfg.neural_vad = false;
        changes.neural_vad = true;
    }
    if !state.is_installed("echo-cancellation") && cfg.aec_enabled {
        cfg.aec_enabled = false;
        changes.aec = true;
    }
    if !state.is_installed("loopback-reference") && cfg.loopback_reference {
        cfg.loopback_reference = false;
        changes.loopback = true;
    }
    changes
}

pub fn require_installed(profile_path: &Path, id: &str) -> Result<()> {
    let now = now_unix();
    let state = FeatureState::load_or_default(profile_path, now)?;
    if state.is_installed(id) {
        return Ok(());
    }
    let name = find(id).map(|f| f.name).unwrap_or(id);
    Err(anyhow!(
        "the '{name}' feature ({id}) is not installed. Install it with `microphone-utilities features install {id}` or open `microphone-utilities features manage`"
    ))
}

/// Serialize read-modify-write updates to `features.toml` across the live
/// processor and short-lived CLI/UI processes. Best-effort: if the lock cannot
/// be acquired within the timeout we still proceed to avoid blocking the user.
fn lock_state() -> Option<crate::instance::NamedLock> {
    match crate::instance::lock_wait(crate::instance::FEATURE_STATE_LOCK_NAME, 5_000) {
        Ok(lock) => lock,
        Err(e) => {
            eprintln!("[Microphone Utilities] feature state lock unavailable: {:#}", e);
            None
        }
    }
}

/// Persist a usage timestamp for one or more features (used by one-shot
/// commands such as `process`, `calibrate`, `enroll`).
pub fn mark_features_used(profile_path: &Path, ids: &[&str], now: u64) -> Result<()> {
    let _lock = lock_state();
    let mut state = FeatureState::load_or_init(profile_path, now)?;
    let mut changed = false;
    for id in ids {
        if state.is_installed(id) {
            state.mark_used(id, now);
            changed = true;
        }
    }
    if changed {
        state.save(profile_path)?;
    }
    Ok(())
}

/// Apply side effects when features are uninstalled: persist turned-off audio
/// settings and remove the auto-start entry if that feature is removed.
pub fn apply_uninstall_side_effects(profile_path: &Path, removed: &[String]) {
    let touch_audio = removed.iter().any(|id| {
        matches!(
            id.as_str(),
            "auto-level"
                | "stereo-presence"
                | "voice-isolation"
                | "neural-isolation"
                | "neural-vad"
                | "echo-cancellation"
                | "loopback-reference"
        )
    });
    if touch_audio {
        let settings_path = config::settings_path(profile_path);
        // Persist the turned-off values under the shared settings lock so a
        // concurrent live/GUI save cannot resurrect an uninstalled segment.
        if let Err(e) = Config::update_settings(&settings_path, |cfg| {
            if removed.iter().any(|id| id == "auto-level") {
                cfg.auto_level = false;
            }
            if removed.iter().any(|id| id == "stereo-presence") {
                cfg.presence = false;
            }
            if removed.iter().any(|id| id == "voice-isolation") {
                cfg.isolation = 0.0;
            }
            if removed.iter().any(|id| id == "neural-isolation") {
                cfg.ml_enabled = false;
            }
            if removed.iter().any(|id| id == "neural-vad") {
                cfg.neural_vad = false;
            }
            if removed.iter().any(|id| id == "echo-cancellation") {
                cfg.aec_enabled = false;
            }
            if removed.iter().any(|id| id == "loopback-reference") {
                cfg.loopback_reference = false;
            }
        }) {
            eprintln!(
                "[Microphone Utilities] could not update settings after uninstall: {:#}",
                e
            );
        }
    }
    if removed.iter().any(|id| id == "auto-update") {
        crate::update::discard_pending(profile_path);
    }
    if removed.iter().any(|id| id == "autostart") {
        #[cfg(windows)]
        {
            if let Err(e) = crate::autostart::uninstall_silent() {
                eprintln!(
                    "[Microphone Utilities] could not remove auto-start entry: {:#}",
                    e
                );
            }
        }
    }
}

/// Install features, persist, and return the user-facing summary.
pub fn install_features(profile_path: &Path, ids: &[String], now: u64) -> Result<String> {
    let _lock = lock_state();
    let mut state = FeatureState::load_or_init(profile_path, now)?;
    let newly = state.install(ids, now)?;
    state.save(profile_path)?;
    if newly.is_empty() {
        Ok(format!("Already installed: {}", ids.join(", ")))
    } else {
        Ok(format!("Installed: {}", newly.join(", ")))
    }
}

/// Uninstall features, persist, and apply side effects.
pub fn uninstall_features(profile_path: &Path, ids: &[String], now: u64) -> Result<String> {
    let _lock = lock_state();
    let mut state = FeatureState::load_or_init(profile_path, now)?;
    let removed = state.uninstall(ids)?;
    state.save(profile_path)?;
    if removed.is_empty() {
        return Ok(format!("Already uninstalled: {}", ids.join(", ")));
    }
    apply_uninstall_side_effects(profile_path, &removed);
    Ok(format!("Uninstalled: {}", removed.join(", ")))
}

/// Replace the installed set with exactly `ids`. Removing existing features
/// applies their uninstall side effects. Used by `install --only` and the
/// installer UI.
pub fn set_installed_features(profile_path: &Path, ids: &[String], now: u64) -> Result<String> {
    let _lock = lock_state();
    if ids.iter().all(|id| id.trim().is_empty()) {
        return Err(anyhow!(
            "no features selected; refusing to uninstall every feature"
        ));
    }
    let defs = FeatureState::validate_ids(ids)?;
    let wanted: Vec<String> = defs.iter().map(|d| d.id.to_string()).collect();
    // A missing file means the backwards-compatible default full install, so
    // choosing a subset during setup also uninstalls (and applies side effects
    // for) every feature that was not selected.
    let mut state = FeatureState::load_or_default(profile_path, now)?;
    let removed: Vec<String> = state
        .installed
        .iter()
        .filter(|id| !wanted.contains(id))
        .cloned()
        .collect();
    state.installed = wanted.clone();
    for id in &wanted {
        state.installed_at.insert(id.clone(), now);
        state.last_used.insert(id.clone(), now);
    }
    state.normalize(now);
    state.save(profile_path)?;
    if !removed.is_empty() {
        apply_uninstall_side_effects(profile_path, &removed);
    }
    let mut msg = format!("Installed features: {}", wanted.join(", "));
    if !removed.is_empty() {
        msg.push_str(&format!(" (uninstalled: {})", removed.join(", ")));
    }
    Ok(msg)
}

/// Update recommendation settings (from CLI or the Feature Manager UI).
pub fn update_recommendation_settings(
    profile_path: &Path,
    enabled: Option<bool>,
    inactive_days: Option<u32>,
    never_recommend: Option<Vec<String>>,
    reset_usage: bool,
    now: u64,
) -> Result<String> {
    let _lock = lock_state();
    let mut state = FeatureState::load_or_init(profile_path, now)?;
    if let Some(enabled) = enabled {
        state.recommendations.enabled = enabled;
    }
    if let Some(days) = inactive_days {
        state.recommendations.inactive_days = days.clamp(1, 3650);
    }
    if let Some(list) = never_recommend {
        let mut cleaned = Vec::new();
        for id in list {
            let id = id.trim().to_string();
            if id.is_empty() {
                continue;
            }
            if let Some(def) = find(&id) {
                if def.available && !def.core && state.is_installed(def.id) {
                    cleaned.push(def.id.to_string());
                }
            } else {
                return Err(anyhow!("unknown feature '{}'", id));
            }
        }
        state.recommendations.never_recommend = cleaned;
    }
    if reset_usage {
        for id in state.installed.clone() {
            state.last_used.insert(id, now);
        }
    }
    state.normalize(now);
    state.save(profile_path)?;
    let enabled = if state.recommendations.enabled { "on" } else { "off" };
    Ok(format!(
        "Uninstall recommendations: {} (unused after {} days{})",
        enabled,
        state.recommendations.inactive_days,
        if reset_usage { "; usage timestamps reset" } else { "" }
    ))
}

/// Human-friendly elapsed duration.
pub fn format_age(now: u64, then: u64) -> String {
    let secs = now.saturating_sub(then);
    if secs < 60 {
        format!("{}s ago", secs)
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < DAY_SECS {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / DAY_SECS)
    }
}

/// Live feature state owned by the control loop. Keeps usage updates in memory
/// and flushes them throttled, merging with concurrent edits from the CLI/UI.
pub struct UsageTracker {
    profile_path: PathBuf,
    state: FeatureState,
    last_text: String,
    dirty: bool,
    last_flush: Instant,
}

impl UsageTracker {
    pub fn load(profile_path: &Path, now: u64) -> Result<Self> {
        let state = FeatureState::load_or_init(profile_path, now)?;
        let last_text = std::fs::read_to_string(state_path(profile_path)).unwrap_or_default();
        Ok(Self {
            profile_path: profile_path.to_path_buf(),
            state,
            last_text,
            dirty: false,
            last_flush: Instant::now(),
        })
    }

    pub fn state(&self) -> &FeatureState {
        &self.state
    }

    /// Reload `features.toml` if another process (CLI or Feature Manager UI)
    /// changed it. Returns true when the state changed.
    pub fn reload_if_changed(&mut self, now: u64) -> Result<bool> {
        let path = state_path(&self.profile_path);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => return Ok(false),
        };
        if text == self.last_text {
            return Ok(false);
        }
        let mut disk: FeatureState = match toml::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                // Remember the bad text so a broken file is logged once per edit
                // instead of on every control-loop tick.
                self.last_text = text;
                return Err(e).with_context(|| format!("failed to parse feature state {}", path.display()));
            }
        };
        disk.normalize(now);
        // Keep newer in-memory usage marks that have not been flushed yet.
        if self.dirty {
            for (id, ts) in &self.state.last_used {
                if let Some(v) = disk.last_used.get_mut(id) {
                    if *ts > *v {
                        *v = *ts;
                    }
                }
            }
        }
        self.state = disk;
        self.last_text = text;
        Ok(true)
    }

    pub fn mark_used(&mut self, id: &str, now: u64) {
        if self.state.is_installed(id) {
            let changed = self.state.last_used.get(id).copied() != Some(now);
            self.state.mark_used(id, now);
            if changed {
                self.dirty = true;
            }
        }
    }

    pub fn maybe_flush(&mut self, now: u64) {
        if self.dirty && self.last_flush.elapsed() >= Duration::from_secs(60) {
            self.flush(now);
        }
    }

    pub fn flush(&mut self, now: u64) {
        if !self.dirty {
            return;
        }
        // Serialize with CLI/UI read-modify-write updates and merge onto the
        // latest on-disk state so their edits and newer usage marks survive.
        let _lock = lock_state();
        let path = state_path(&self.profile_path);
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(mut disk) = toml::from_str::<FeatureState>(&text) {
                disk.normalize(now);
                for (id, ts) in &self.state.last_used {
                    if let Some(v) = disk.last_used.get_mut(id) {
                        if *ts > *v {
                            *v = *ts;
                        }
                    }
                }
                self.state = disk;
            }
        }
        match self.state.save(&self.profile_path) {
            Ok(()) => {
                self.last_text = std::fs::read_to_string(&path).unwrap_or_default();
                self.dirty = false;
                self.last_flush = Instant::now();
            }
            Err(e) => {
                eprintln!("[Microphone Utilities] failed to save feature usage: {:#}", e);
            }
        }
    }
}

impl Drop for UsageTracker {
    fn drop(&mut self) {
        if self.dirty {
            self.flush(now_unix());
        }
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// JSON snapshot for the Feature Manager UI.
pub fn state_json(profile_path: &Path, mode: &str, now: u64) -> Result<String> {
    let initialized = state_path(profile_path).exists();
    let state = FeatureState::load_or_default(profile_path, now)?;
    let recs = state.recommendations_with(now, None);
    let rec_ids: Vec<&str> = recs.iter().map(|r| r.id.as_str()).collect();
    let mut out = String::new();
    out.push('{');
    out.push_str(&format!("\"mode\":\"{}\",", json_escape(mode)));
    out.push_str(&format!("\"initialized\":{},", initialized));
    out.push_str(&format!("\"now\":{},", now));
    out.push_str("\"features\":[");
    for (i, f) in catalog().iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let installed = state.is_installed(f.id);
        let installed_at = state.installed_at.get(f.id).copied().unwrap_or(now);
        let last_used = state.last_used.get(f.id).copied().unwrap_or(installed_at);
        let never = state.recommendations.never_recommend.iter().any(|x| x == f.id);
        let recommended = rec_ids.contains(&f.id);
        out.push('{');
        out.push_str(&format!("\"id\":\"{}\",", json_escape(f.id)));
        out.push_str(&format!("\"name\":\"{}\",", json_escape(f.name)));
        out.push_str(&format!("\"description\":\"{}\",", json_escape(f.description)));
        out.push_str(&format!("\"core\":{},", f.core));
        out.push_str(&format!("\"available\":{},", f.available));
        out.push_str(&format!("\"installed\":{},", installed));
        out.push_str(&format!("\"installed_at\":{},", installed_at));
        out.push_str(&format!("\"last_used\":{},", last_used));
        out.push_str(&format!("\"last_used_secs_ago\":{},", now.saturating_sub(last_used)));
        out.push_str(&format!("\"installed_secs_ago\":{},", now.saturating_sub(installed_at)));
        out.push_str(&format!("\"never_recommend\":{},", never));
        out.push_str(&format!("\"recommended\":{}", recommended));
        out.push('}');
    }
    out.push_str("],\"recommendations\":{");
    out.push_str(&format!("\"enabled\":{},", state.recommendations.enabled));
    out.push_str(&format!("\"inactive_days\":{},", state.recommendations.inactive_days));
    out.push_str(&format!("\"count\":{},", recs.len()));
    out.push_str("\"never_recommend\":[");
    for (i, id) in state.recommendations.never_recommend.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!("\"{}\"", json_escape(id)));
    }
    out.push_str("]}}");
    Ok(out)
}

/// Human-readable explanation of one feature (or the list of ids when `id` is None).
pub fn explain_feature(
    id: Option<&str>,
    profile_path: &Path,
    state: &FeatureState,
    now: u64,
) -> Result<String> {
    let Some(id) = id.map(str::trim).filter(|s| !s.is_empty()) else {
        let mut out = String::from("Feature ids (use `features explain <ID>` for details):\n");
        for f in catalog() {
            out.push_str(&format!(
                "  {:<18} {:<24} {}{}\n",
                f.id,
                f.name,
                if f.available { "" } else { "(unavailable on this build/platform) " },
                if f.core { "[core]" } else { "" }
            ));
        }
        return Ok(out);
    };
    let def = find(id).ok_or_else(|| {
        anyhow!(
            "unknown feature '{}'; available: {}",
            id,
            available_ids().join(", ")
        )
    })?;
    let installed = state.is_installed(def.id);
    let mut out = String::new();
    out.push_str(&format!("{} ({})\n", def.name, def.id));
    out.push_str(&format!("  Description : {}\n", def.description));
    out.push_str(&format!(
        "  Status      : {}\n",
        if installed { "installed" } else { "not installed" }
    ));
    out.push_str(&format!(
        "  Available   : {}\n",
        if def.available { "yes, in this build/platform" } else { "no, not included in this build/platform" }
    ));
    out.push_str(&format!("  Core        : {}\n", if def.core { "yes (never recommended for uninstall)" } else { "no" }));
    if installed {
        let installed_at = state.installed_at.get(def.id).copied().unwrap_or(now);
        let last_used = state.last_used.get(def.id).copied().unwrap_or(installed_at);
        out.push_str(&format!("  Installed   : {}\n", format_age(now, installed_at)));
        out.push_str(&format!("  Last used   : {}\n", format_age(now, last_used)));
        let never = state.recommendations.never_recommend.iter().any(|x| x == def.id);
        out.push_str(&format!(
            "  Uninstall   : {}recommendable after {} unused days; never-recommend {}\n",
            if def.core { "never recommended; " } else { "" },
            state.recommendations.inactive_days,
            if never { "on" } else { "off" }
        ));
        out.push_str(&format!("  Side effects: {}\n", uninstall_effect_text(def.id)));
    } else if def.available {
        out.push_str("  Install with: microphone-utilities features install ");
        out.push_str(def.id);
        out.push('\n');
    } else {
        out.push_str("  Not offered by this build/platform, so it cannot be installed here.\n");
    }
    out.push_str(&format!("  State file  : {}\n", state_path(profile_path).display()));
    Ok(out)
}

/// Short description of what uninstalling a feature turns off or removes.
pub fn uninstall_effect_text(id: &str) -> &'static str {
    match id {
        "voice-isolation" => "turns off isolation in settings.toml; profile data is kept",
        "auto-level" => "turns off auto_level in settings.toml",
        "stereo-presence" => "turns off presence in settings.toml",
        "neural-isolation" => "turns off ml_enabled in settings.toml",
        "neural-vad" => "turns off neural_vad in settings.toml",
        "echo-cancellation" => "turns off aec_enabled in settings.toml",
        "loopback-reference" => "turns off loopback_reference in settings.toml",
        "autostart" => "removes the per-user HKCU Run auto-start entry on Windows",
        "auto-update" => "discards any staged update and stops update checks",
        "ipc-control" => "stops the live IPC server; the running processor stops",
        "tray-ui" => "closes the tray helper; the core processor keeps running",
        "offline-processing" => "disables process/bench offline commands",
        "calibration" => "disables the terminal calibration HUD",
        "debug-capture" => "disables --record-debug snippets",
        _ => "no extra settings side effects",
    }
}

/// Result of auditing `features.toml` without changing it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeatureAudit {
    pub issues: Vec<String>,
    pub exists: bool,
    pub installed: usize,
}

/// Inspect the raw `features.toml` for stale ids, old schema versions, missing
/// timestamps, and invalid recommendation entries. Read-only.
pub fn audit_feature_state(profile_path: &Path) -> Result<FeatureAudit> {
    let path = state_path(profile_path);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(FeatureAudit {
                issues: vec!["features.toml does not exist yet; defaults apply on first load".to_string()],
                exists: false,
                installed: 0,
            });
        }
        Err(e) => return Err(e).with_context(|| format!("failed to read {}", path.display())),
    };
    let state: FeatureState = toml::from_str(&text)
        .with_context(|| format!("failed to parse feature state {}", path.display()))?;
    let mut issues = Vec::new();
    if state.version != STATE_VERSION {
        issues.push(format!(
            "schema version {} (current version {}) will be migrated on load",
            state.version, STATE_VERSION
        ));
    }
    let order = catalog();
    let mut seen = std::collections::BTreeSet::new();
    for id in &state.installed {
        if !seen.insert(id.as_str()) {
            issues.push(format!("duplicate installed id '{}'", id));
        }
        match order.iter().find(|f| f.id == id) {
            Some(f) if f.available => {}
            Some(_) => issues.push(format!("installed id '{}' is not available on this build/platform", id)),
            None => issues.push(format!("unknown installed id '{}'", id)),
        }
        if !state.installed_at.contains_key(id) {
            issues.push(format!("missing installed_at timestamp for '{}'", id));
        }
        if !state.last_used.contains_key(id) {
            issues.push(format!("missing last_used timestamp for '{}'", id));
        }
    }
    for id in state.installed_at.keys().chain(state.last_used.keys()) {
        if !state.is_installed(id) {
            issues.push(format!("stale timestamp entry for uninstalled id '{}'", id));
        }
    }
    for id in &state.recommendations.never_recommend {
        let valid = order.iter().any(|f| f.id == id && f.available && !f.core) && state.is_installed(id);
        if !valid {
            issues.push(format!("invalid never-recommend entry '{}'", id));
        }
    }
    if state.recommendations.inactive_days == 0 || state.recommendations.inactive_days > 3650 {
        issues.push(format!(
            "inactive_days {} is out of range (1..3650)",
            state.recommendations.inactive_days
        ));
    }
    // Unknown top-level keys are preserved intentionally; mention them as info only.
    if let Ok(table) = text.parse::<toml::Table>() {
        let known = ["version", "installed", "installed_at", "last_used", "recommendations"];
        for key in table.keys() {
            if !known.contains(&key.as_str()) {
                issues.push(format!("unknown top-level key '{}' (preserved on save)", key));
            }
        }
    }
    Ok(FeatureAudit { issues, exists: true, installed: state.installed.len() })
}

/// Audit `features.toml` and optionally rewrite a normalized copy (`fix`).
pub fn audit_features_file(profile_path: &Path, now: u64, fix: bool) -> Result<String> {
    let audit = audit_feature_state(profile_path)?;
    let mut out = format!("Feature audit: {}\n", state_path(profile_path).display());
    if audit.issues.is_empty() {
        out.push_str(&format!("  OK: {} installed feature(s), schema v{}, no issues found\n", audit.installed, STATE_VERSION));
    } else {
        for issue in &audit.issues {
            out.push_str(&format!("  - {}\n", issue));
        }
    }
    if fix {
        let _lock = lock_state();
        let mut state = FeatureState::load_or_default(profile_path, now)?;
        state.normalize(now);
        state.save(profile_path)?;
        out.push_str(&format!(
            "Fix applied: features.toml normalized ({} installed feature(s)); unknown top-level keys preserved.\n",
            FeatureState::load_or_default(profile_path, now)?.installed.len()
        ));
    } else if !audit.issues.is_empty() {
        out.push_str("Run `microphone-utilities features audit --fix` to normalize the file.\n");
    }
    Ok(out)
}

/// CLI summary used by `features list`.
pub fn format_state_summary(profile_path: &Path, state: &FeatureState, now: u64) -> String {
    let mut out = String::new();
    let rec_on = if state.recommendations.enabled { "on" } else { "off" };
    out.push_str(&format!(
        "Feature state: {}\n",
        state_path(profile_path).display()
    ));
    out.push_str(&format!(
        "Installed {}/{} features | uninstall recommendations: {} (unused after {} days)\n",
        state.installed.len(),
        available_ids().len(),
        rec_on,
        state.recommendations.inactive_days
    ));
    for f in catalog() {
        if !f.available {
            out.push_str(&format!("  [ ] {:<18} {:<23} not included in this build/platform\n", f.id, f.name));
            continue;
        }
        let mark = if state.is_installed(f.id) { "x" } else { " " };
        let mut line = format!("  [{}] {:<18} {:<23}", mark, f.id, f.name);
        if state.is_installed(f.id) {
            let last = state.last_used.get(f.id).copied().unwrap_or(now);
            line.push_str(&format!("last used {}", format_age(now, last)));
            if state.recommendations.never_recommend.iter().any(|x| x == f.id) {
                line.push_str(" (never recommend)");
            }
        } else {
            line.push_str("not installed");
        }
        if f.core {
            line.push_str(" [core]");
        }
        out.push_str(&line);
        out.push('\n');
    }
    let recs = state.recommendations(now);
    if !state.recommendations.enabled {
        out.push_str("Uninstall recommendations are turned off.\n");
    } else if recs.is_empty() {
        out.push_str("Unused-feature recommendations: none\n");
    } else {
        out.push_str("Unused-feature recommendations:\n");
        for r in recs {
            out.push_str(&format!(
                "  - {} ({}) has not been used for {} days\n",
                r.name, r.id, r.days_unused
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mu_features_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn default_state_installs_all_available() {
        let dir = temp_dir("default");
        let profile = dir.join("profile.toml");
        let now = 1_000_000u64;
        let state = FeatureState::load_or_default(&profile, now).unwrap();
        for id in available_ids() {
            assert!(state.is_installed(&id), "{} should be installed", id);
        }
        assert!(!state.is_installed("tray-ui") || cfg!(feature = "tray"));
        assert!(state.recommendations(now).is_empty());
        // Missing file is not created by the read-only default loader.
        assert!(!state_path(&profile).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recommendations_respect_threshold_core_exclusions_and_master_switch() {
        let now = 100 * DAY_SECS;
        let mut state = FeatureState::default_all(now);
        // Everything unused for 45 days except core and stereo-presence.
        for id in state.installed.clone() {
            state.last_used.insert(id.clone(), now - 45 * DAY_SECS);
        }
        state.last_used.insert("stereo-presence".into(), now - DAY_SECS);
        let recs = state.recommendations(now);
        assert!(recs.iter().any(|r| r.id == "auto-level" && r.days_unused == 45));
        assert!(!recs.iter().any(|r| r.id == "voice-isolation"), "core is never recommended");
        assert!(!recs.iter().any(|r| r.id == "stereo-presence"), "recently used");
        // Previewing a lower threshold picks up stereo-presence too.
        let preview = state.recommendations_with(now, Some(1));
        assert!(preview.iter().any(|r| r.id == "stereo-presence"));

        state.recommendations.never_recommend.push("auto-level".into());
        let recs = state.recommendations(now);
        assert!(!recs.iter().any(|r| r.id == "auto-level"));

        state.recommendations.enabled = false;
        assert!(state.recommendations(now).is_empty());
        assert!(state.recommendations_with(now, Some(0)).is_empty());
    }

    #[test]
    fn install_uninstall_and_gates_work_and_persist() {
        let dir = temp_dir("install");
        let profile = dir.join("profile.toml");
        let now = 50 * DAY_SECS;
        // Seed without `autostart` so the test never touches the real HKCU Run key.
        let mut seed = FeatureState::default();
        seed.installed = vec![
            "auto-level".to_string(),
            "stereo-presence".to_string(),
            "voice-isolation".to_string(),
        ];
        seed.save(&profile).unwrap();
        let msg = set_installed_features(&profile, &["voice-isolation".into()], now).unwrap();
        assert!(msg.contains("voice-isolation"));
        let state = FeatureState::load_or_default(&profile, now).unwrap();
        assert!(state.is_installed("voice-isolation"));
        assert!(!state.is_installed("auto-level"));

        let mut cfg = Config::default();
        let changes = apply_gates(&mut cfg, &state);
        assert!(changes.auto_level && changes.presence);
        assert!(!cfg.auto_level && !cfg.presence);
        assert_eq!(cfg.isolation, 0.92);

        let err = uninstall_features(&profile, &["nope".into()], now).unwrap_err();
        assert!(err.to_string().contains("unknown feature"));

        // Uninstalling an installed feature persists and updates settings.
        config::Config { auto_level: true, presence: true, isolation: 0.9, ..Config::default() }
            .save(&config::settings_path(&profile))
            .unwrap();
        let msg = uninstall_features(&profile, &["voice-isolation".into()], now).unwrap();
        assert!(msg.contains("Uninstalled"));
        let cfg = Config::load(&config::settings_path(&profile)).unwrap();
        assert_eq!(cfg.isolation, 0.0);
        let state = FeatureState::load_or_default(&profile, now).unwrap();
        assert!(!state.is_installed("voice-isolation"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recommendation_settings_update_and_reset_usage() {
        let dir = temp_dir("recs");
        let profile = dir.join("profile.toml");
        let now = 80 * DAY_SECS;
        let mut state = FeatureState::default_all(1);
        state.last_used.insert("auto-level".into(), 1);
        state.save(&profile).unwrap();

        let recs = state.recommendations(now);
        assert!(recs.iter().any(|r| r.id == "auto-level"));

        update_recommendation_settings(&profile, Some(false), Some(7), None, false, now).unwrap();
        let state = FeatureState::load_or_default(&profile, now).unwrap();
        assert!(!state.recommendations.enabled);
        assert_eq!(state.recommendations.inactive_days, 7);
        assert!(state.recommendations(now).is_empty());

        update_recommendation_settings(
            &profile,
            Some(true),
            Some(30),
            Some(vec!["auto-level".into()]),
            true,
            now,
        )
        .unwrap();
        let state = FeatureState::load_or_default(&profile, now).unwrap();
        assert!(state.recommendations.enabled);
        assert!(state.recommendations.never_recommend.contains(&"auto-level".to_string()));
        assert!(state.recommendations(now).is_empty(), "reset usage clears old timestamps");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usage_tracker_flushes_and_merges() {
        let dir = temp_dir("usage");
        let profile = dir.join("profile.toml");
        let now = 10 * DAY_SECS;
        let mut tracker = UsageTracker::load(&profile, now).unwrap();
        tracker.mark_used("auto-level", now + 100);
        // Simulate an external UI edit to recommendation settings.
        let mut state = FeatureState::load_or_default(&profile, now + 100).unwrap();
        state.recommendations.inactive_days = 14;
        state.save(&profile).unwrap();
        tracker.flush(now + 100);
        let state = FeatureState::load_or_default(&profile, now + 100).unwrap();
        assert_eq!(state.last_used.get("auto-level"), Some(&(now + 100)));
        assert_eq!(state.recommendations.inactive_days, 14);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usage_tracker_preserves_startup_mark_over_concurrent_cli_write() {
        let dir = temp_dir("usage_race");
        let profile = dir.join("profile.toml");
        let now = 100 * DAY_SECS;
        let mut seed = FeatureState::default_all(now);
        // Use a feature available on every platform; the persisted merge is
        // the same for platform-specific startup marks such as `autostart`.
        seed.last_used.insert("voice-isolation".into(), now - 40 * DAY_SECS);
        seed.save(&profile).unwrap();

        let mut tracker = UsageTracker::load(&profile, now).unwrap();
        tracker.mark_used("voice-isolation", now);
        // Simulate `send quit` persisting an IPC usage mark after startup while
        // the tracker still holds the newer in-memory startup timestamp.
        mark_features_used(&profile, &["ipc-control"], now).unwrap();
        tracker.flush(now);

        let state = FeatureState::load_or_default(&profile, now).unwrap();
        assert_eq!(state.last_used.get("voice-isolation"), Some(&now));
        assert_eq!(state.last_used.get("ipc-control"), Some(&now));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v1_feature_state_migrates_and_installs_new_features() {
        let dir = temp_dir("migrate");
        let profile = dir.join("profile.toml");
        let now = 100 * DAY_SECS;
        let text = format!(
            "version = 1\ninstalled = [\"voice-isolation\", \"auto-level\"]\n[recommendations]\nenabled = true\ninactive_days = 30\nnever_recommend = []\n"
        );
        std::fs::write(state_path(&profile), text).unwrap();
        let state = FeatureState::load_or_default(&profile, now).unwrap();
        assert_eq!(state.version, STATE_VERSION);
        assert!(state.is_installed("voice-isolation"));
        assert!(state.is_installed("auto-level"));
        assert!(state.is_installed("echo-cancellation"));
        assert!(state.is_installed("debug-capture"));
        assert_eq!(state.installed_at.get("echo-cancellation"), Some(&now));
        // Gating turns off uninstalled neural/AEC settings.
        let mut cfg = Config { ml_enabled: true, neural_vad: true, aec_enabled: true, loopback_reference: true, ..Config::default() };
        let mut trimmed = FeatureState::default();
        trimmed.installed = vec!["voice-isolation".into()];
        let changes = apply_gates(&mut cfg, &trimmed);
        assert!(changes.ml && changes.neural_vad && changes.aec && changes.loopback);
        assert!(!cfg.ml_enabled && !cfg.neural_vad && !cfg.aec_enabled && !cfg.loopback_reference);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn future_state_version_is_rejected_and_unknown_keys_are_preserved() {
        let dir = temp_dir("future");
        let profile = dir.join("profile.toml");
        std::fs::write(
            state_path(&profile),
            "version = 999\ninstalled = [\"voice-isolation\"]\nfuture_key = \"keep\"\n",
        )
        .unwrap();
        let err = FeatureState::load_or_default(&profile, 100).unwrap_err().to_string();
        assert!(err.contains("schema version"), "unexpected error: {err}");
        // Older schema with an unknown key can be loaded and saved without losing it.
        let mut state = FeatureState::default();
        state.version = STATE_VERSION;
        state.installed = vec!["voice-isolation".to_string()];
        state.save(&profile).unwrap();
        let text = std::fs::read_to_string(state_path(&profile)).unwrap();
        let mut table: toml::Table = text.parse().unwrap();
        table.insert("future_key".into(), toml::Value::String("keep".into()));
        std::fs::write(state_path(&profile), toml::to_string(&table).unwrap()).unwrap();
        let mut loaded = FeatureState::load_or_default(&profile, 100).unwrap();
        loaded.install(&["auto-level".to_string()], 100).unwrap();
        loaded.save(&profile).unwrap();
        let saved: toml::Table = std::fs::read_to_string(state_path(&profile)).unwrap().parse().unwrap();
        assert_eq!(saved.get("future_key").and_then(|v| v.as_str()), Some("keep"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn explain_feature_lists_ids_and_details() {
        let dir = temp_dir("explain");
        let profile = dir.join("profile.toml");
        let now = 10 * DAY_SECS;
        let state = FeatureState::default_all(now);
        let list = explain_feature(None, &profile, &state, now).unwrap();
        assert!(list.contains("voice-isolation"));
        assert!(list.contains("neural-vad"));
        let detail = explain_feature(Some("autostart"), &profile, &state, now).unwrap();
        assert!(detail.contains("Logon auto-start"));
        assert!(detail.contains("installed"));
        assert!(explain_feature(Some("nope"), &profile, &state, now).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn audit_finds_stale_entries_and_fix_normalizes_while_keeping_unknown_keys() {
        let dir = temp_dir("audit");
        let profile = dir.join("profile.toml");
        let now = 100 * DAY_SECS;
        let raw = format!(
            "version = 1\ninstalled = [\"voice-isolation\", \"ghost\", \"voice-isolation\"]\nfuture_key = \"keep\"\n[installed_at]\nvoice-isolation = 5\nstale = 9\n[last_used]\nvoice-isolation = 5\n[recommendations]\nenabled = true\ninactive_days = 0\nnever_recommend = [\"ghost\", \"auto-level\"]\n"
        );
        std::fs::write(state_path(&profile), raw).unwrap();
        let audit = audit_feature_state(&profile).unwrap();
        assert!(audit.exists);
        assert!(audit.issues.iter().any(|i| i.contains("schema version 1")));
        assert!(audit.issues.iter().any(|i| i.contains("unknown installed id 'ghost'")));
        assert!(audit.issues.iter().any(|i| i.contains("duplicate installed id")));
        assert!(audit.issues.iter().any(|i| i.contains("stale timestamp entry")));
        assert!(audit.issues.iter().any(|i| i.contains("invalid never-recommend")));
        assert!(audit.issues.iter().any(|i| i.contains("future_key")));
        let out = audit_features_file(&profile, now, true).unwrap();
        assert!(out.contains("Fix applied"));
        let cleaned = FeatureState::load_or_default(&profile, now).unwrap();
        assert!(!cleaned.is_installed("ghost"));
        assert!(cleaned.is_installed("voice-isolation"));
        assert_eq!(cleaned.recommendations.inactive_days, 1);
        let saved: toml::Table = std::fs::read_to_string(state_path(&profile)).unwrap().parse().unwrap();
        assert!(saved.contains_key("future_key"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_snapshot_has_expected_shape() {
        let dir = temp_dir("json");
        let profile = dir.join("profile.toml");
        let now = 40 * DAY_SECS;
        let mut state = FeatureState::default_all(1);
        state.last_used.insert("auto-level".into(), 1);
        state.save(&profile).unwrap();
        let json = state_json(&profile, "manage", now).unwrap();
        assert!(json.contains("\"mode\":\"manage\""));
        assert!(json.contains("\"id\":\"voice-isolation\""));
        assert!(json.contains("\"recommended\":true"));
        assert!(json.contains("\"count\":"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
