use anyhow::{anyhow, Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::Cli;

/// Cross-process lock used for read-modify-write changes to `settings.toml`.
pub const SETTINGS_LOCK_NAME: &str = "Local\\Microphone Utilities settings";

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
    /// FFT analysis/synthesis frame length in samples (power of two, 256..4096).
    pub fft_len: usize,
    /// Overlap-add hop size in samples (must divide `fft_len`, overlap 2..8x).
    pub hop: usize,
    /// Per-band adaptive noise floor attenuation (applied through voice isolation).
    pub adaptive_noise_floor: bool,
    /// Maximum per-band adaptive noise attenuation multiplier 0..1 (default 0.9).
    pub adaptive_noise_strength: f32,
    /// EMA learning rate for the per-band adaptive noise floor (0.001..0.25, default 0.02).
    pub adaptive_noise_attack: f32,
    /// Suppress short broadband transients (clicks, taps, keyboard/door slams) via spectral flux.
    pub transient_suppression: bool,
    /// Use 4x oversampled inter-sample peak detection and smoothed gain limiting.
    pub true_peak_limiter: bool,
    /// Automatically check GitHub Releases for updates and install them using `update_mode`.
    pub auto_update: bool,
    /// When to install updates: "immediate", "background", "on-exit", or "next-launch".
    pub update_mode: String,
    /// Optional persistent input device substring.
    pub input: Option<String>,
    /// Optional persistent output device substring.
    pub output: Option<String>,
    /// Native app theme: "system" follows the Windows app theme, "light", "dark",
    /// "monochrome", or "custom".
    pub theme: String,
    /// Accent color ("#rrggbb") for the native app theme.
    pub accent: String,
    /// App icon color: "app" (follow the accent), "windows" (follow the Windows
    /// accent), "monochrome" (black and white), or a custom "#rrggbb" color.
    pub icon_accent: String,
    /// Background color ("#rrggbb") for the custom theme.
    pub custom_bg: String,
    /// Card and panel color ("#rrggbb") for the custom theme.
    pub custom_card: String,
    /// Minimize the native app window to the system tray instead of exiting it.
    pub close_to_tray: bool,
    /// First-run setup choice: "" (not chosen yet), "full", "tray", or "core".
    pub setup_choice: String,
    /// Display name of the active voice profile (stored profiles live in `profiles/`).
    pub profile_name: String,
    /// Interface language: "en", "es", or "de".
    pub language: String,
    /// Enable the optional quantized neural speaker/mask model (`--ml`).
    pub ml_enabled: bool,
    /// Blend strength 0..1 for the neural isolation model and voice probability.
    pub ml_strength: f32,
    /// Optional path to a custom `.muml` neural isolation model.
    pub ml_model: Option<String>,
    /// Use the dedicated neural VAD model for speech/noise decisions.
    pub neural_vad: bool,
    /// Optional path to a custom `.muml` VAD model.
    pub vad_model: Option<String>,
    /// Enable acoustic echo cancellation (NLMS) using a speaker/loopback reference.
    pub aec_enabled: bool,
    /// Echo canceller filter length in samples (64..2048; ~5 ms at 256 taps/48 kHz).
    pub aec_taps: usize,
    /// Learn from loopback audio as an automatic "not-me" reference.
    pub loopback_reference: bool,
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
            fft_len: 1024,
            hop: 256,
            adaptive_noise_floor: true,
            adaptive_noise_strength: 0.9,
            adaptive_noise_attack: 0.02,
            transient_suppression: true,
            true_peak_limiter: true,
            auto_update: true,
            update_mode: "next-launch".to_string(),
            input: None,
            output: None,
            theme: "system".to_string(),
            accent: "#4f46e5".to_string(),
            icon_accent: "app".to_string(),
            custom_bg: "#f5f6fa".to_string(),
            custom_card: "#ffffff".to_string(),
            close_to_tray: true,
            setup_choice: String::new(),
            profile_name: "default".to_string(),
            language: "en".to_string(),
            ml_enabled: false,
            ml_strength: 0.85,
            ml_model: None,
            neural_vad: false,
            vad_model: None,
            aec_enabled: false,
            aec_taps: 512,
            loopback_reference: false,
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
        self.adaptive_noise_strength = finite(self.adaptive_noise_strength, defaults.adaptive_noise_strength)
            .clamp(0.0, 1.0);
        self.adaptive_noise_attack = finite(self.adaptive_noise_attack, defaults.adaptive_noise_attack)
            .clamp(0.001, 0.25);
        // Accept underscores as well as hyphens and fall back to the safe default.
        let update_mode = self.update_mode.trim().to_ascii_lowercase().replace('_', "-");
        self.update_mode = match update_mode.as_str() {
            "immediate" | "background" | "on-exit" | "next-launch" => update_mode,
            _ => defaults.update_mode,
        };
        let theme = self.theme.trim().to_ascii_lowercase();
        self.theme = match theme.as_str() {
            "system" | "light" | "dark" | "monochrome" | "custom" => theme,
            _ => defaults.theme,
        };
        self.accent = normalize_accent(&self.accent).unwrap_or(defaults.accent);
        self.icon_accent =
            normalize_icon_accent(&self.icon_accent).unwrap_or(defaults.icon_accent);
        let setup = self.setup_choice.trim().to_ascii_lowercase();
        self.setup_choice = match setup.as_str() {
            "full" => "full",
            "tray" | "tray-only" => "tray",
            "core" | "core-only" | "background" => "core",
            _ => "",
        }
        .to_string();
        self.custom_bg = normalize_hex_color(&self.custom_bg).unwrap_or(defaults.custom_bg);
        self.custom_card =
            normalize_hex_color(&self.custom_card).unwrap_or(defaults.custom_card);
        const VALID_FFT: [usize; 5] = [256, 512, 1024, 2048, 4096];
        if !VALID_FFT.contains(&self.fft_len) {
            self.fft_len = defaults.fft_len;
        }
        // Keep the overlap-add factor in 2..=8x and require an exact divisor
        // so COLA normalization stays valid for the Hann window.
        let overlaps = if self.hop == 0 {
            0
        } else if self.fft_len % self.hop == 0 {
            self.fft_len / self.hop
        } else {
            0
        };
        if !(2..=8).contains(&overlaps) {
            self.hop = self.fft_len / 4;
        }
        self.input = self
            .input
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        self.output = self
            .output
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let language = self.language.trim().to_ascii_lowercase();
        self.language = match language.as_str() {
            "es" | "es-es" => "es".to_string(),
            "de" | "de-de" => "de".to_string(),
            _ => "en".to_string(),
        };
        // Display name only: drop control characters and cap the length so a
        // hand-edited settings.toml cannot break the title bar or status line.
        let cleaned: String = self
            .profile_name
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect::<String>()
            .trim()
            .to_string();
        self.profile_name = if cleaned.is_empty() { "default".to_string() } else { cleaned };
        self.ml_strength = finite(self.ml_strength, defaults.ml_strength).clamp(0.0, 1.0);
        self.aec_taps = self.aec_taps.clamp(64, 2048);
        self.ml_model = normalize_optional_path(self.ml_model.take());
        self.vad_model = normalize_optional_path(self.vad_model.take());
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        // Preserve unknown top-level keys written by newer versions so an older
        // executable does not silently drop settings it does not understand.
        let known_text = toml::to_string(self).context("failed to serialize settings")?;
        let known: toml::Table =
            toml::from_str(&known_text).context("failed to read serialized settings")?;
        let mut merged: toml::Table = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok())
            .unwrap_or_default();
        for (key, value) in known {
            merged.insert(key, value);
        }
        let text = toml::to_string_pretty(&merged).context("failed to serialize settings")?;
        write_atomic(path, &text)
    }

    /// Write only this config, without merging keys from an existing file at
    /// `path`. Used by `settings --reset` and `--export`, where stale or
    /// unknown keys in the destination must not survive.
    pub fn write_clean(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).context("failed to serialize settings")?;
        write_atomic(path, &text)
    }

    /// Apply one change to `settings.toml` under the cross-process settings
    /// lock without losing concurrent edits or unknown keys from newer builds.
    pub fn update_settings<F>(path: &Path, mutate: F) -> Result<Config>
    where
        F: FnOnce(&mut Config),
    {
        let _lock = crate::instance::lock_wait(SETTINGS_LOCK_NAME, 2000).ok().flatten();
        let mut cfg = Config::load(path)?;
        mutate(&mut cfg);
        cfg.sanitize();
        cfg.save(path)?;
        Ok(cfg)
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
        if let Some(preset) = cli.latency_ms {
            let (fft_len, hop) = preset.dims();
            self.fft_len = fft_len;
            self.hop = hop;
        }
        if cli.adaptive_noise {
            self.adaptive_noise_floor = true;
        } else if cli.no_adaptive_noise {
            self.adaptive_noise_floor = false;
        }
        if let Some(v) = cli.noise_gate_strength {
            if v.is_finite() {
                self.adaptive_noise_strength = v.clamp(0.0, 1.0);
            }
        }
        if let Some(v) = cli.noise_gate_attack {
            if v.is_finite() {
                self.adaptive_noise_attack = v.clamp(0.001, 0.25);
            }
        }
        if cli.transient_suppression {
            self.transient_suppression = true;
        } else if cli.no_transient_suppression {
            self.transient_suppression = false;
        }
        if cli.true_peak_limiter {
            self.true_peak_limiter = true;
        } else if cli.no_true_peak_limiter {
            self.true_peak_limiter = false;
        }
        if cli.auto_update {
            self.auto_update = true;
        } else if cli.no_auto_update {
            self.auto_update = false;
        }
        if let Some(mode) = cli.update_mode {
            self.update_mode = mode.as_str().to_string();
        }
        if cli.ml {
            self.ml_enabled = true;
        } else if cli.no_ml {
            self.ml_enabled = false;
        }
        if let Some(v) = cli.ml_strength {
            if v.is_finite() {
                self.ml_strength = v.clamp(0.0, 1.0);
            }
        }
        if let Some(v) = &cli.ml_model {
            self.ml_model = normalize_optional_path(Some(v.clone()));
        }
        if cli.neural_vad {
            self.neural_vad = true;
        } else if cli.no_neural_vad {
            self.neural_vad = false;
        }
        if let Some(v) = &cli.vad_model {
            self.vad_model = normalize_optional_path(Some(v.clone()));
        }
        if cli.aec {
            self.aec_enabled = true;
        } else if cli.no_aec {
            self.aec_enabled = false;
        }
        if let Some(v) = cli.aec_taps {
            self.aec_taps = v.clamp(64, 2048);
        }
        if cli.loopback_reference {
            self.loopback_reference = true;
        } else if cli.no_loopback_reference {
            self.loopback_reference = false;
        }
        if let Some(v) = &cli.input {
            // Empty/whitespace string clears a persisted device choice.
            let t = v.trim();
            self.input = if t.is_empty() { None } else { Some(t.to_string()) };
        }
        if let Some(v) = &cli.output {
            let t = v.trim();
            self.output = if t.is_empty() { None } else { Some(t.to_string()) };
        }
    }
}

fn normalize_optional_path(value: Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Normalize an accent value: `"windows"` (use the native Windows accent
/// color) or a `#rrggbb` hex color.
pub fn normalize_accent(input: &str) -> Option<String> {
    let trimmed = input.trim().to_ascii_lowercase();
    if matches!(trimmed.as_str(), "windows" | "system" | "win") {
        return Some("windows".to_string());
    }
    normalize_hex_color(&trimmed)
}

/// Normalize an app icon color setting: `"app"` (follow the accent),
/// `"windows"` (follow the Windows accent), `"monochrome"` (black and white),
/// or a `#rrggbb` hex color.
pub fn normalize_icon_accent(input: &str) -> Option<String> {
    let trimmed = input.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "app" | "accent" | "same" | "match" => return Some("app".to_string()),
        "windows" | "system" | "win" => return Some("windows".to_string()),
        "monochrome" | "mono" | "black" | "bw" | "black-white" | "blackandwhite" => {
            return Some("monochrome".to_string())
        }
        _ => {}
    }
    normalize_hex_color(&trimmed)
}

/// Convert a Windows DWM `AccentColor` DWORD (0xAABBGGRR) to RGB.
pub fn accent_dword_to_rgb(dword: u32) -> (u8, u8, u8) {
    ((dword & 0xff) as u8, ((dword >> 8) & 0xff) as u8, ((dword >> 16) & 0xff) as u8)
}

/// Read the native Windows accent color as `#rrggbb`. Falls back to the
/// default indigo when the value is unavailable (or on non-Windows hosts).
pub fn windows_accent_hex() -> String {
    // The GUI asks for the Windows accent many times per frame (palette,
    // previews, swatches). Cache the lookup briefly so the registry is read at
    // most every 2 seconds, while the GUI poll keeps the live-follow behavior.
    let cache = accent_cache();
    if let Ok(guard) = cache.lock() {
        if let Some((at, value)) = guard.as_ref() {
            if at.elapsed() < std::time::Duration::from_secs(2) {
                return value.clone();
            }
        }
    }
    let value = read_windows_accent_hex();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((std::time::Instant::now(), value.clone()));
    }
    value
}

fn accent_cache() -> &'static std::sync::Mutex<Option<(std::time::Instant, String)>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<(std::time::Instant, String)>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

/// Drop the cached Windows accent so the next call reads the registry again.
pub fn invalidate_windows_accent_cache() {
    if let Ok(mut guard) = accent_cache().lock() {
        *guard = None;
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn read_windows_accent_hex() -> String {
    #[cfg(windows)]
    {
        if let Some(dword) = read_windows_accent_dword() {
            let (r, g, b) = accent_dword_to_rgb(dword);
            if r | g | b != 0 {
                return format!("#{r:02x}{g:02x}{b:02x}");
            }
        }
    }
    if let Ok(v) = std::env::var("MU_WINDOWS_ACCENT") {
        if let Some(hex) = normalize_hex_color(&v) {
            return hex;
        }
    }
    "#4f46e5".to_string()
}

#[cfg(windows)]
fn read_windows_accent_dword() -> Option<u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let wide = |s: &str| -> Vec<u16> { std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect() };
    let subkey = wide("Software\\Microsoft\\Windows\\DWM");
    let value = wide("AccentColor");
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut std::ffi::c_void,
            &mut size,
        )
    };
    if status == ERROR_SUCCESS {
        Some(data)
    } else {
        None
    }
}

/// Read the Windows app theme (`AppsUseLightTheme`). `Some(true)` means
/// Windows is in dark mode; `None` when the value is unavailable (non-Windows).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_dark_mode() -> Option<bool> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        let wide = |s: &str| -> Vec<u16> {
            std::ffi::OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let value = wide("AppsUseLightTheme");
        let mut data: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                &mut data as *mut u32 as *mut std::ffi::c_void,
                &mut size,
            )
        };
        if status == ERROR_SUCCESS {
            Some(data == 0)
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Resolve an accent setting (`"windows"` or hex) to a concrete lower-case hex.
pub fn resolve_accent(value: &str) -> String {
    match normalize_accent(value).as_deref() {
        Some("windows") => windows_accent_hex(),
        Some(hex) => hex.to_string(),
        None => "#4f46e5".to_string(),
    }
}

/// Normalize a user color to lower-case `#rrggbb`. Accepts `#rgb` and `#rrggbb`
/// with or without the leading `#`. Returns `None` for anything else.
pub fn normalize_hex_color(input: &str) -> Option<String> {
    let text = input.trim().trim_start_matches('#');
    let expanded: String = match text.len() {
        3 => text
            .chars()
            .flat_map(|c| [c, c])
            .collect::<String>(),
        6 => text.to_string(),
        _ => return None,
    };
    if !expanded.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{}", expanded.to_ascii_lowercase()))
}

/// Write via a unique sibling temp file + rename so a crash or concurrent
/// reader never sees a half-written file. If rename is transiently blocked
/// (e.g. a scanner/other writer), retry briefly before failing atomically
/// instead of falling back to a non-atomic direct write.
pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<()> {
    write_atomic_bytes(path, text.as_bytes())
}

/// Binary variant of [`write_atomic`] for generated assets such as the icon.
pub(crate) fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let pid = std::process::id();
    let mut tmp_path = None;
    let mut last_err = None;
    for _ in 0..16 {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = path.with_file_name(format!(".{}.{}.{}.tmp", file_name, pid, n));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(bytes).and_then(|_| f.sync_all()) {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(e).with_context(|| format!("failed to write {}", candidate.display()));
                }
                tmp_path = Some(candidate);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = Some(e);
                continue;
            }
            Err(e) => {
                return Err(e).with_context(|| format!("failed to create temp file beside {}", path.display()));
            }
        }
    }
    let tmp = tmp_path.ok_or_else(|| {
        anyhow!(
            "failed to create a unique temp file beside {}: {}",
            path.display(),
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "name collision".to_string())
        )
    })?;
    let mut rename_err = None;
    for _ in 0..10 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                rename_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(rename_err
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow!("failed to replace {}", path.display())))
    .with_context(|| format!("failed to atomically replace {}", path.display()))
}

/// Copy an existing file to `<name>.bak` beside it (replacing an older backup).
/// Returns `Ok(None)` when the source file does not exist.
pub fn backup_file(path: &Path) -> Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let backup = path.with_file_name(format!("{file_name}.bak"));
    std::fs::copy(path, &backup)
        .with_context(|| format!("failed to back up {} to {}", path.display(), backup.display()))?;
    Ok(Some(backup))
}

/// Write an effective settings snapshot to `dest` (validated/sanitized first).
pub(crate) fn export_settings_file(dest: &Path, cfg: &Config) -> Result<()> {
    let mut clean = cfg.clone();
    clean.sanitize();
    clean.write_clean(dest)
}

/// Settings live next to the voice profile (`settings.toml`).
pub fn settings_path(profile_path: &Path) -> PathBuf {
    profile_path.with_file_name("settings.toml")
}

/// Per-run IPC auth token lives beside the settings/profile (`ipc.token`).
pub fn ipc_token_path(profile_path: &Path) -> PathBuf {
    profile_path.with_file_name("ipc.token")
}

/// Per-device adaptive noise-floor snapshots live beside profile/settings.
pub fn noise_profiles_path(profile_path: &Path) -> PathBuf {
    profile_path.with_file_name("noise_profiles.toml")
}

/// Folder for opt-in privacy-bounded debug capture WAV snippets (stored next
/// to the profile directory so it is easy for the user to find and delete).
pub fn debug_capture_dir(profile_path: &Path) -> PathBuf {
    profile_path
        .parent()
        .map(|p| p.join("debug-capture"))
        .unwrap_or_else(|| PathBuf::from("debug-capture"))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_cleans_profile_name() {
        let mut cfg = Config {
            profile_name: "  bad\nname\twith\u{0007}controls  ".to_string(),
            ..Config::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.profile_name, "badnamewithcontrols");
        cfg.profile_name = "   ".to_string();
        cfg.sanitize();
        assert_eq!(cfg.profile_name, "default");
        cfg.profile_name = "x".repeat(200);
        cfg.sanitize();
        assert_eq!(cfg.profile_name.chars().count(), 64);
    }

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
            fft_len: 300,
            hop: 0,
            adaptive_noise_strength: 2.0,
            adaptive_noise_attack: 0.0,
            update_mode: "bogus".into(),
            theme: "BOGUS".into(),
            accent: "not-a-color".into(),
            custom_bg: "#ABC".into(),
            custom_card: "".into(),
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
        assert_eq!(cfg.fft_len, 1024);
        assert_eq!(cfg.hop, 256);
        assert_eq!(cfg.adaptive_noise_strength, 1.0);
        assert_eq!(cfg.adaptive_noise_attack, 0.001);
        assert_eq!(cfg.update_mode, "next-launch");
        assert_eq!(cfg.theme, "system");
        assert_eq!(cfg.accent, "#4f46e5");
        assert_eq!(cfg.custom_bg, "#aabbcc");
        assert_eq!(cfg.custom_card, "#ffffff");
        assert_eq!(cfg.setup_choice, "");
        assert!(cfg.close_to_tray);
        assert!(cfg.auto_update);
        assert_eq!(cfg.input, None);
        assert_eq!(cfg.output.as_deref(), Some("CABLE Input"));
    }

    #[test]
    fn sanitize_validates_fft_and_hop_geometry() {
        let mut cfg = Config { fft_len: 512, hop: 128, ..Config::default() };
        cfg.sanitize();
        assert_eq!((cfg.fft_len, cfg.hop), (512, 128));

        // Non-divisor hop falls back to a quarter-frame hop.
        let mut cfg = Config { fft_len: 1024, hop: 300, ..Config::default() };
        cfg.sanitize();
        assert_eq!((cfg.fft_len, cfg.hop), (1024, 256));

        // Overlap factor must stay between 2x and 8x.
        let mut cfg = Config { fft_len: 1024, hop: 64, ..Config::default() };
        cfg.sanitize();
        assert_eq!(cfg.hop, 256);
        let mut cfg = Config { fft_len: 1024, hop: 1024, ..Config::default() };
        cfg.sanitize();
        assert_eq!(cfg.hop, 256);
    }

    #[test]
    fn update_settings_is_a_read_modify_write_that_preserves_unknown_keys() {
        let path = std::env::temp_dir().join(format!("mu_settings_update_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, "gain_db = 2.0\nfuture_option = \"keep-me\"\n").unwrap();
        let updated = Config::update_settings(&path, |cfg| cfg.gain_db = 5.0).unwrap();
        assert_eq!(updated.gain_db, 5.0);
        let saved: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(saved.get("future_option").and_then(|v| v.as_str()), Some("keep-me"));
        assert_eq!(saved.get("gain_db").and_then(|v| v.as_float()), Some(5.0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn save_preserves_unknown_settings_keys() {
        let path = std::env::temp_dir().join(format!("mu_settings_unknown_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, "gain_db = 2.0\nfuture_option = \"keep-me\"\n").unwrap();
        let mut cfg = Config::load(&path).unwrap();
        cfg.gain_db = -3.0;
        cfg.save(&path).unwrap();
        let saved: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(saved.get("future_option").and_then(|v| v.as_str()), Some("keep-me"));
        assert_eq!(saved.get("gain_db").and_then(|v| v.as_float()), Some(-3.0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn icon_accent_accepts_modes_and_hex() {
        assert_eq!(normalize_icon_accent("app").as_deref(), Some("app"));
        assert_eq!(normalize_icon_accent("accent").as_deref(), Some("app"));
        assert_eq!(normalize_icon_accent("Windows").as_deref(), Some("windows"));
        assert_eq!(normalize_icon_accent("monochrome").as_deref(), Some("monochrome"));
        assert_eq!(normalize_icon_accent("black-white").as_deref(), Some("monochrome"));
        assert_eq!(normalize_icon_accent("#ABCDEF").as_deref(), Some("#abcdef"));
        assert_eq!(normalize_icon_accent("nonsense"), None);
        let mut cfg = Config {
            icon_accent: "bogus".to_string(),
            ..Config::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.icon_accent, "app");
        let mut cfg = Config {
            accent: "#4f46e5".to_string(),
            icon_accent: "monochrome".to_string(),
            ..Config::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.icon_accent, "monochrome");
        assert_eq!(cfg.accent, "#4f46e5");
    }

    #[test]
    fn sanitize_accepts_only_known_themes() {
        for theme in ["light", "dark", "system", "monochrome", "custom"] {
            let mut cfg = Config { theme: theme.to_uppercase(), ..Config::default() };
            cfg.sanitize();
            assert_eq!(cfg.theme, theme);
        }
        assert_eq!(normalize_hex_color("#4F46E5").as_deref(), Some("#4f46e5"));
        assert_eq!(normalize_hex_color("abc").as_deref(), Some("#aabbcc"));
        assert_eq!(normalize_hex_color("#12345"), None);
        assert_eq!(normalize_hex_color("#gggggg"), None);
        assert_eq!(normalize_accent("Windows").as_deref(), Some("windows"));
        assert_eq!(normalize_accent("#4F46E5").as_deref(), Some("#4f46e5"));
        assert_eq!(normalize_accent("nonsense"), None);
        assert_eq!(resolve_accent("windows"), windows_accent_hex());
        assert_eq!(accent_dword_to_rgb(0xFFDC5A7F), (0x7f, 0x5a, 0xdc));
        // Older settings files without the new fields keep safe defaults.
        let old: Config = toml::from_str("gain_db = 1.5\n").unwrap();
        assert_eq!(old.theme, "system");
        assert!(old.close_to_tray);
        assert_eq!(old.language, "en");
        assert!(!old.ml_enabled);
        assert_eq!(old.ml_strength, 0.85);
        assert_eq!(old.aec_taps, 512);
        assert_eq!(old.setup_choice, "");
    }

    #[test]
    fn backup_file_copies_existing_and_skips_missing() {
        let dir = std::env::temp_dir().join(format!("mu_backup_file_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        assert!(backup_file(&path).unwrap().is_none());
        std::fs::write(&path, "gain_db = 3.0\n").unwrap();
        let backup = backup_file(&path).unwrap().expect("backup should be created");
        assert_eq!(backup, dir.join("settings.toml.bak"));
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "gain_db = 3.0\n");
        // A second backup replaces the older one with the current contents.
        std::fs::write(&path, "gain_db = -2.0\n").unwrap();
        backup_file(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "gain_db = -2.0\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_settings_file_validates_and_writes_defaults() {
        let dir = std::env::temp_dir().join(format!("mu_export_settings_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dest = dir.join("exported.toml");
        let mut cfg = Config { gain_db: 999.0, isolation: f32::NAN, ..Config::default() };
        cfg.sanitize();
        cfg.gain_db = 999.0; // unsanitized on purpose: export must sanitize again
        export_settings_file(&dest, &cfg).unwrap();
        let loaded = Config::load(&dest).unwrap();
        assert_eq!(loaded.gain_db, 120.0);
        assert_eq!(loaded.isolation, 0.92);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_normalizes_setup_choice() {
        for (input, expected) in [
            ("full", "full"),
            ("TRAY-ONLY", "tray"),
            (" background ", "core"),
            ("bogus", ""),
        ] {
            let mut cfg = Config {
                setup_choice: input.to_string(),
                ..Config::default()
            };
            cfg.sanitize();
            assert_eq!(cfg.setup_choice, expected, "input {input:?}");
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
