#![cfg_attr(all(windows, feature = "gui", not(test)), windows_subsystem = "windows")]

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use crossbeam_channel::{bounded, Receiver, Sender};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    Arc,
};
use std::thread;
use std::time::{Duration, Instant};

mod aec;
mod app_icon;
mod audio;
mod autostart;
mod bench;
mod calibrate;
mod config;
mod diagnostics;
mod dsp;
mod feature_ui;
mod features;
#[cfg(all(feature = "gui", windows))]
mod gui;
mod i18n;
mod instance;
mod ipc;
mod loopback;
mod ml;
mod noise_profile;
mod profile;
mod profiles;
mod service;
mod uninstall;
mod update;
#[cfg(feature = "tray")]
mod tray;

use config::Config;
use dsp::Processor;
use features::FeatureState;
use profile::VoiceProfile;

#[derive(Parser, Debug, Clone)]
#[command(name = "Microphone Utilities", version, about = "Microphone Utilities: background voice isolation, auto-leveling, and stereo presence.")]
pub struct Cli {
    /// Run mode.
    #[arg(long, value_enum, default_value_t = RunMode::Background, global = true)]
    pub mode: RunMode,

    /// Input device name (substring match). Default: system default input.
    #[arg(long, global = true)]
    pub input: Option<String>,

    /// Output device name (substring match). Default: system default output.
    /// Tip: set this to a virtual cable input (e.g. VB-CABLE) and use that cable as your mic in apps.
    #[arg(long, global = true)]
    pub output: Option<String>,

    /// Extra gain in dB applied to your voice after processing (can be very large or negative).
    #[arg(long, global = true, allow_hyphen_values = true)]
    pub gain_db: Option<f32>,

    /// Auto-level target RMS in dBFS (lower = quieter). Typical: -18 to -12.
    #[arg(long, global = true, allow_hyphen_values = true)]
    pub target_dbfs: Option<f32>,

    /// Force automatic dynamic leveling (AGC) on, overriding settings.toml.
    #[arg(long, global = true, conflicts_with = "no_auto_level")]
    pub auto_level: bool,

    /// Disable automatic dynamic leveling (AGC).
    #[arg(long, global = true)]
    pub no_auto_level: bool,

    /// How aggressively to suppress non-voice audio (0.0 = off, 1.0 = hard gate).
    #[arg(long, global = true)]
    pub isolation: Option<f32>,

    /// Force stereo presence enhancement on, overriding settings.toml.
    #[arg(long, global = true, conflicts_with = "no_presence")]
    pub presence: bool,

    /// Disable stereo presence enhancement.
    #[arg(long, global = true)]
    pub no_presence: bool,

    /// Stereo presence / spatial widening strength 0..1 (default 0.7).
    #[arg(long, global = true)]
    pub presence_strength: Option<f32>,

    /// Interaural time difference for the front-facing stereo image in microseconds (0..60, default 20).
    #[arg(long, global = true)]
    pub spatial_itd_us: Option<f32>,

    /// IPC auth token for `send` (default: read from ipc.token or MU_IPC_TOKEN).
    #[arg(long, global = true)]
    pub token: Option<String>,

    /// Detach into a clean background process and return immediately (Windows).
    #[arg(long, global = true)]
    pub daemon: bool,

    /// Internal: set by the logon auto-start entry to record auto-start usage.
    #[arg(long, global = true, hide = true)]
    pub autostarted: bool,

    /// Internal: run the lightweight system tray helper (no window, no audio processing in this process).
    #[arg(long, global = true, hide = true)]
    pub tray_helper: bool,

    /// With --install-autostart: use the tray helper (core plus tray icon) instead of headless core only.
    #[arg(long, global = true, hide = true)]
    pub autostart_tray: bool,

    /// Append daemon logs to this file (rotated at 5 MB); only applies to --daemon.
    #[arg(long, global = true, value_name = "PATH")]
    pub log_file: Option<PathBuf>,

    /// Install a per-user Windows logon auto-start entry (HKCU Run) and exit.
    #[arg(long, global = true)]
    pub install_autostart: bool,

    /// Remove the per-user Windows auto-start entry and exit.
    #[arg(long, global = true)]
    pub uninstall_autostart: bool,

    /// Uninstall Microphone Utilities: stop the running app and remove shortcuts,
    /// Apps & Features registration, and auto-start. Deletion of the program folder
    /// is optional (you are asked; use --remove-files or --keep-files to skip the prompt).
    /// Your profile, settings, and feature state are always kept.
    #[arg(long, global = true)]
    pub uninstall: bool,

    /// With --uninstall: keep the program files and remove only shortcuts, startup, and registration.
    #[arg(long, global = true, conflicts_with = "remove_files")]
    pub keep_files: bool,

    /// With --uninstall: delete the installed program folder without prompting.
    #[arg(long, global = true)]
    pub remove_files: bool,

    /// Output peak ceiling in dBFS for the brickwall limiter (default -0.5).
    #[arg(long, global = true, allow_hyphen_values = true)]
    pub limiter_dbfs: Option<f32>,

    /// DSP latency preset: ultra (256/64, ~4 ms lookahead, highest CPU), low (512/128, ~8 ms), normal (1024/256, ~16 ms).
    #[arg(long, global = true, value_enum, value_name = "PRESET")]
    pub latency_ms: Option<LatencyPreset>,

    /// Force the per-band adaptive noise floor on, overriding settings.toml.
    #[arg(long, global = true, conflicts_with = "no_adaptive_noise")]
    pub adaptive_noise: bool,

    /// Disable the per-band adaptive noise floor.
    #[arg(long, global = true)]
    pub no_adaptive_noise: bool,

    /// Maximum per-band adaptive noise attenuation multiplier 0..1 (default 0.9).
    #[arg(long, global = true)]
    pub noise_gate_strength: Option<f32>,

    /// EMA learning rate for the per-band adaptive noise floor, 0.001..0.25 (default 0.02).
    #[arg(long, global = true)]
    pub noise_gate_attack: Option<f32>,

    /// Force transient suppression on (attenuate clicks, taps, and door slams).
    #[arg(long, global = true, conflicts_with = "no_transient_suppression")]
    pub transient_suppression: bool,

    /// Disable transient suppression.
    #[arg(long, global = true)]
    pub no_transient_suppression: bool,

    /// Force the 4x oversampled true-peak limiter on.
    #[arg(long, global = true, conflicts_with = "no_true_peak_limiter")]
    pub true_peak_limiter: bool,

    /// Disable the true-peak limiter (use simple sample-peak soft limiter).
    #[arg(long, global = true)]
    pub no_true_peak_limiter: bool,

    /// Force automatic update checks on, overriding settings.toml.
    #[arg(long, global = true, conflicts_with = "no_auto_update")]
    pub auto_update: bool,

    /// Disable automatic update checks.
    #[arg(long, global = true)]
    pub no_auto_update: bool,

    /// When to install updates: immediate, background, on-exit, or next-launch.
    #[arg(long, global = true, value_enum, value_name = "MODE")]
    pub update_mode: Option<UpdateModeArg>,

    /// Print detailed DSP/CPU telemetry every second instead of every 5 seconds.
    #[arg(long, global = true)]
    pub stats: bool,

    /// Suppress informational console messages where possible.
    #[arg(long, short = 'q', global = true)]
    pub quiet: bool,

    /// Persist the effective settings (including CLI overrides) to settings.toml.
    #[arg(long, global = true)]
    pub save_settings: bool,

    /// Path to config/profile directory file (default: %APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml).
    #[arg(long, global = true)]
    pub profile: Option<PathBuf>,

    /// Force the neural speaker-isolation model on (opt-in; default from settings.toml).
    #[arg(long, global = true, conflicts_with = "no_ml")]
    pub ml: bool,

    /// Disable the neural speaker-isolation model.
    #[arg(long, global = true)]
    pub no_ml: bool,

    /// Neural speaker-mask blend strength 0..1 (default 0.85).
    #[arg(long, global = true)]
    pub ml_strength: Option<f32>,

    /// Path to a custom .muml speaker model (default: embedded model).
    #[arg(long, global = true)]
    pub ml_model: Option<String>,

    /// Force the neural voice-activity detector on (opt-in).
    #[arg(long, global = true, conflicts_with = "no_neural_vad")]
    pub neural_vad: bool,

    /// Disable the neural voice-activity detector.
    #[arg(long, global = true)]
    pub no_neural_vad: bool,

    /// Path to a custom .muml VAD model (default: embedded model).
    #[arg(long, global = true)]
    pub vad_model: Option<String>,

    /// Force acoustic echo cancellation on (NLMS with WASAPI loopback reference).
    #[arg(long, global = true, conflicts_with = "no_aec")]
    pub aec: bool,

    /// Disable acoustic echo cancellation.
    #[arg(long, global = true)]
    pub no_aec: bool,

    /// AEC adaptive filter length in taps, 64..2048 (default 512).
    #[arg(long, global = true)]
    pub aec_taps: Option<usize>,

    /// Force WASAPI loopback reference capture on (learns "not me" from system audio on Windows).
    #[arg(long, global = true, conflicts_with = "no_loopback_reference")]
    pub loopback_reference: bool,

    /// Disable WASAPI loopback reference capture.
    #[arg(long, global = true)]
    pub no_loopback_reference: bool,

    /// Record privacy-bounded raw/processed debug WAV snippets (requires the debug-capture feature).
    #[arg(long, global = true)]
    pub record_debug: bool,

    /// Maximum debug snippets to keep in the debug folder (default 20).
    #[arg(long, global = true)]
    pub debug_max_files: Option<usize>,

    /// Seconds captured per debug snippet, 0.5..10 (default 3).
    #[arg(long, global = true)]
    pub debug_seconds: Option<f32>,

    /// Internal: run as the Windows service dispatcher body.
    #[arg(long, global = true, hide = true)]
    pub service_run: bool,

    /// Internal: remove logon auto-start and staged updates (used by MSI uninstall).
    #[arg(long, global = true, hide = true)]
    pub cleanup_autostart: bool,


    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum RunMode {
    /// Run as a plain background process (no UI). Most efficient.
    Background,
    /// Run with a system tray icon for quick controls (requires --features tray).
    Tray,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum LatencyPreset {
    /// 512-sample FFT / 128-sample hop (~8 ms algorithmic lookahead).
    Low,
    /// 1024-sample FFT / 256-sample hop (~16 ms algorithmic lookahead, default).
    Normal,
    /// 256-sample FFT / 64-sample hop (~4 ms algorithmic lookahead, highest CPU, coarsest spectrum).
    Ultra,
}

impl LatencyPreset {
    pub fn dims(self) -> (usize, usize) {
        match self {
            LatencyPreset::Low => (512, 128),
            LatencyPreset::Normal => (1024, 256),
            LatencyPreset::Ultra => (256, 64),
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum UpdateModeArg {
    /// Install right away and restart the app.
    Immediate,
    /// Download silently; install at the next app exit and restart automatically.
    Background,
    /// Install when the app is closed (no automatic restart).
    OnExit,
    /// Install when the app starts again.
    NextLaunch,
}

impl UpdateModeArg {
    pub fn as_str(self) -> &'static str {
        match self {
            UpdateModeArg::Immediate => "immediate",
            UpdateModeArg::Background => "background",
            UpdateModeArg::OnExit => "on-exit",
            UpdateModeArg::NextLaunch => "next-launch",
        }
    }
}

#[derive(Subcommand, Debug, Clone)]
pub enum Command {
    /// List audio input/output devices.
    ListDevices,
    /// Record a short enrollment sample of YOUR voice and save a profile.
    Enroll {
        /// Seconds to record.
        #[arg(long, default_value_t = 20)]
        seconds: u32,
        /// Optional label file to save the raw sample for review.
        #[arg(long)]
        sample_out: Option<PathBuf>,
    },
    /// Label an audio sample as "me" or "not-me" to refine the profile.
    Label {
        /// Path to a WAV file (mono or multi-channel).
        file: PathBuf,
        /// Label for this sample.
        #[arg(long, value_enum)]
        as_: LabelKind,
    },
    /// Show current profile info.
    ProfileInfo,
    /// Backup/transfer/migrate/reset the voice profile.
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    /// Show resolved settings (settings.toml + CLI overrides).
    Settings {
        /// Print settings as JSON (can be combined with --check).
        #[arg(long, conflicts_with_all = ["path", "export", "import", "reset"])]
        json: bool,
        /// Validate settings.toml: unknown keys, normalized or clamped values, parse errors.
        #[arg(long, conflicts_with_all = ["path", "export", "import", "reset"])]
        check: bool,
        /// Print the paths of settings, profile, feature, noise, and token files.
        #[arg(long, conflicts_with_all = ["export", "import", "reset"])]
        path: bool,
        /// Write the effective settings to a TOML file (validated first).
        #[arg(long, value_name = "FILE", conflicts_with_all = ["import", "reset"])]
        export: Option<PathBuf>,
        /// Validate and import a settings TOML file (existing settings are backed up).
        #[arg(long, value_name = "FILE", conflicts_with = "reset")]
        import: Option<PathBuf>,
        /// Back up the current settings.toml and restore built-in defaults.
        #[arg(long)]
        reset: bool,
    },
    /// Run health checks (profile, settings, features, models, audio, install, IPC, updates).
    Doctor {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show version, build capabilities, paths, and platform information.
    Info {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Inspect or reset saved per-device adaptive noise-floor snapshots.
    Noise {
        #[command(subcommand)]
        action: Option<NoiseAction>,
    },
    /// Inspect and test the built-in or custom .muml neural models.
    Models {
        #[command(subcommand)]
        action: Option<ModelAction>,
    },
    /// Send a live control command to a running instance over local IPC.
    Send {
        /// Command and arguments, e.g. "me", "not-me", "bypass", "gain 6", "status".
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        args: Vec<String>,
    },
    /// Offline WAV -> WAV processing with the exact same DSP pipeline.
    Process {
        /// Input WAV file or folder.
        #[arg(value_name = "IN_WAV")]
        in_file: PathBuf,
        /// Output WAV file or folder.
        #[arg(value_name = "OUT_WAV")]
        out_file: PathBuf,
        /// With a folder input, also process WAV files in sub-folders.
        #[arg(long)]
        recursive: bool,
        /// With a folder input, print a CSV report (`input,output,status,error`).
        #[arg(long)]
        csv: bool,
    },
    /// Interactive terminal calibration HUD with live probability and m/n hotkeys.
    Calibrate,
    /// Install feature segments during setup (default: all available; use --only to choose).
    Install {
        /// Install only these feature ids (comma-separated or repeated); replaces the installed set.
        #[arg(long, value_delimiter = ',', value_name = "FEATURE")]
        only: Vec<String>,
        /// Open the interactive Feature Manager installation picker in your browser.
        #[arg(long, conflicts_with = "only")]
        ui: bool,
        /// Print the Feature Manager URL instead of opening the browser (with --ui).
        #[arg(long, requires = "ui")]
        no_open: bool,
    },
    /// Manage optional feature segments and unused-feature uninstall recommendations.
    Features {
        #[command(subcommand)]
        action: Option<FeaturesAction>,
    },
    /// Open the Feature Manager UI to install/uninstall features and edit recommendations.
    Manage {
        /// Print the Feature Manager URL instead of opening the browser.
        #[arg(long)]
        no_open: bool,
    },
    /// Automatic updates: check, install, show status, or set install timing.
    Update {
        #[command(subcommand)]
        action: Option<UpdateAction>,
    },
    /// Open the native settings window (updates, features, recommendations).
    Ui,
    /// Measure audio-quality metrics (SI-SDR, SNR, SegSNR, STOI-style) on WAV fixtures.
    Bench {
        /// Folder with fixtures: pairs named `<name>-clean.wav` and `<name>-noisy.wav`.
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
        /// Print a CSV table instead of the text table.
        #[arg(long, conflicts_with = "json")]
        csv: bool,
        /// Seconds of synthetic speech/noise when --dir is omitted (default 4).
        #[arg(long, default_value_t = 4.0)]
        seconds: f32,
    },
    /// Manage the optional Windows background service (install/uninstall/status).
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
    /// Run the live processor (default if no subcommand given).
    Run,
}

#[derive(Subcommand, Debug, Clone)]
pub enum NoiseAction {
    /// List saved per-device noise floors for the active profile (default).
    Status {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Remove saved noise floors (configured input by default; --all removes every device).
    Reset {
        /// Remove every saved device snapshot instead of just the configured input.
        #[arg(long)]
        all: bool,
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug, Clone)]
pub enum ModelAction {
    /// Show model header info and run a test inference (default).
    Info {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Test a speaker model and/or VAD model with real DSP features from synthetic speech and room noise.
    Test {
        /// Custom speaker model file (default: embedded model).
        #[arg(long, value_name = "FILE")]
        model: Option<PathBuf>,
        /// Custom VAD model file (default: embedded model).
        #[arg(long, value_name = "FILE")]
        vad_model: Option<PathBuf>,
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug, Clone)]
pub enum ServiceAction {
    /// Install the Windows service (Administrator required).
    Install,
    /// Stop and remove the Windows service (Administrator required).
    Uninstall,
    /// Show the Windows service status.
    Status,
}

#[derive(Subcommand, Debug, Clone)]
pub enum UpdateAction {
    /// Check GitHub Releases for a newer version (downloads and stages it).
    Check,
    /// Install a staged update now (the app restarts after the swap).
    Install,
    /// Show update status and settings.
    Status,
    /// Set when updates install: immediate, background, on-exit, or next-launch.
    Mode {
        /// Install timing.
        // Field name differs from the global `--mode` flag so clap arg ids
        // do not collide (the positional is still `update mode <MODE>`).
        #[arg(value_enum, value_name = "MODE")]
        timing: UpdateModeArg,
    },
}

#[derive(Subcommand, Debug, Clone)]
pub enum FeaturesAction {
    /// List installed/available features, usage, and uninstall recommendations.
    List {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Install one or more available features.
    Install {
        /// Feature ids to install (comma-separated or repeated).
        #[arg(required = true, value_delimiter = ',', value_name = "FEATURE")]
        features: Vec<String>,
    },
    /// Uninstall one or more installed features and apply their side effects.
    Uninstall {
        /// Feature ids to uninstall (comma-separated or repeated).
        #[arg(required = true, value_delimiter = ',', value_name = "FEATURE")]
        features: Vec<String>,
    },
    /// Show, preview, or edit uninstall recommendation settings.
    Recommend {
        /// Preview which features would be recommended after N unused days (does not change settings).
        #[arg(long, value_name = "DAYS")]
        days: Option<u32>,
        /// Turn uninstall recommendations off everywhere.
        #[arg(long, conflicts_with = "on")]
        off: bool,
        /// Turn uninstall recommendations on.
        #[arg(long)]
        on: bool,
        /// Never recommend uninstalling these features (comma-separated; replaces the list).
        #[arg(long, value_delimiter = ',', value_name = "FEATURE", conflicts_with = "clear_never")]
        never: Vec<String>,
        /// Clear the never-recommend list.
        #[arg(long)]
        clear_never: bool,
        /// Reset usage timestamps to now so nothing is recommended until unused again.
        #[arg(long)]
        reset_usage: bool,
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Explain a feature (or list feature ids): status, timestamps, and uninstall effects.
    Explain {
        /// Feature id to explain (omit to list every feature id).
        id: Option<String>,
    },
    /// Check features.toml for stale/invalid entries; --fix rewrites a normalized state.
    Audit {
        /// Apply fixes by saving a normalized features.toml (unknown keys are kept).
        #[arg(long)]
        fix: bool,
    },
    /// Open the Feature Manager UI.
    Manage {
        /// Print the Feature Manager URL instead of opening the browser.
        #[arg(long)]
        no_open: bool,
    },
}

#[derive(Subcommand, Debug, Clone)]
pub enum ProfileAction {
    /// Score a WAV file (or every WAV in a folder) against the active profile.
    Score {
        /// WAV file or folder to score.
        file: PathBuf,
        /// Print machine-readable JSON.
        #[arg(long, conflicts_with = "csv")]
        json: bool,
        /// Print one CSV row per scored file (batch folders recommended).
        #[arg(long)]
        csv: bool,
    },
    /// Compare two profiles (use 'active' for the active profile or a saved profile name).
    Compare {
        /// First profile: 'active' or a saved profile name.
        a: String,
        /// Second profile: 'active' or a saved profile name.
        b: String,
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Export the current voice profile to a TOML file (an existing file is backed up).
    Export {
        /// Destination file to write.
        file: PathBuf,
    },
    /// Import a previously exported voice profile (the existing profile is backed up first).
    Import {
        /// Source profile TOML file to import.
        file: PathBuf,
    },
    /// Reset to an untrained profile (the existing profile is backed up first).
    Reset,
    /// Rewrite a profile (default: the active profile) as the current schema with an embedded checksum.
    Migrate {
        /// Optional profile TOML file to migrate in place instead of the active profile.
        file: Option<PathBuf>,
    },
    /// Save the active voice profile under a name (multi-profile).
    Save {
        /// Profile name (letters, digits, '-', '_', up to 32 chars).
        name: String,
    },
    /// Make a saved named profile the active profile.
    Use {
        /// Saved profile name.
        name: String,
    },
    /// List saved named profiles.
    List,
    /// Delete a saved named profile.
    Remove {
        /// Saved profile name.
        name: String,
    },
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum LabelKind {
    Me,
    NotMe,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlMsg {
    SetGainDb(f32),
    SetIsolation(f32),
    SetAutoLevel(bool),
    SetPresence(bool),
    SetPresenceStrength(f32),
    ToggleBypass,
    LabelMe,
    LabelNotMe,
    ResetNoiseFloor,
    SwitchProfile(String),
    SaveProfile(String),
    SetBypass(bool),
    ReloadSettings,
    Quit,
}

/// Live audio-path telemetry shared with IPC status and `--stats`.
#[derive(Debug, Default)]
pub struct AudioTelemetry {
    pub underruns: AtomicU64,
    pub latency_us: AtomicU32,
    pub buffered_frames: AtomicUsize,
    /// Fixed ring capacity in frames (2 s at the buffer's design rate).
    pub max_buffered_frames: AtomicUsize,
    /// High-water mark of observed ring occupancy.
    pub peak_buffered_frames: AtomicUsize,
    pub in_frames: AtomicU64,
    pub out_frames: AtomicU64,
    pub produced_frames: AtomicU64,
}

pub struct SharedState {
    pub bypass: AtomicBool,
    pub running: AtomicBool,
    /// Set by the stream error callback or the control loop to ask the audio
    /// supervisor to tear down and reopen capture/output streams.
    pub audio_restart: AtomicBool,
    /// Latest settings snapshot waiting to be applied by the audio supervisor
    /// (used for live FFT/hop and input/output device changes).
    pub pending_config: parking_lot::Mutex<Option<Config>>,
    /// True while the `ipc-control` feature is installed and the IPC server is live.
    pub ipc_enabled: AtomicBool,
    /// Set by the IPC server after an authenticated command so the control loop
    /// can record `ipc-control` usage.
    pub ipc_used: AtomicBool,
    pub telemetry: Arc<AudioTelemetry>,
    /// Active profile path (used by the IPC `profiles` command).
    pub profile_path: PathBuf,
    /// Far-end (system audio loopback) reference ring consumed by the AEC.
    pub far_end: Arc<loopback::FarEndBuffer>,
    /// Recent far-end history used for loopback "not me" learning.
    pub far_history: Arc<loopback::FarEndBuffer>,
    /// Input sample rate reported by the audio supervisor (for loopback resampling/learning).
    pub input_rate: Arc<AtomicU32>,
    /// Requests the loopback capture thread to stop.
    pub loopback_stop: Arc<AtomicBool>,
    /// True once the loopback capture thread has been started.
    pub loopback_started: AtomicBool,
    /// Optional debug-capture recorder, set when `--record-debug` is active.
    pub debug: parking_lot::Mutex<Option<Arc<diagnostics::DebugRecorder>>>,
    /// Last measured AEC echo-return-loss-enhancement in dB, stored as f32 bits.
    pub aec_erle_db: AtomicU32,
    /// Latest listening-test stream failure, consumed by the native GUI so a
    /// failed audio start shows an error banner instead of failing silently.
    pub monitor_error: parking_lot::Mutex<Option<String>>,
}

impl SharedState {
    pub fn new(profile_path: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            bypass: AtomicBool::new(false),
            running: AtomicBool::new(true),
            audio_restart: AtomicBool::new(false),
            pending_config: parking_lot::Mutex::new(None),
            ipc_enabled: AtomicBool::new(false),
            ipc_used: AtomicBool::new(false),
            telemetry: Arc::new(AudioTelemetry::default()),
            profile_path,
            far_end: Arc::new(loopback::FarEndBuffer::new(48_000 * 2)),
            far_history: Arc::new(loopback::FarEndBuffer::new(48_000 * 30)),
            input_rate: Arc::new(AtomicU32::new(48_000)),
            loopback_stop: Arc::new(AtomicBool::new(false)),
            loopback_started: AtomicBool::new(false),
            debug: parking_lot::Mutex::new(None),
            aec_erle_db: AtomicU32::new(0),
            monitor_error: parking_lot::Mutex::new(None),
        })
    }
}

/// Profile-writing commands (enroll, label, calibrate) must not run while a live
/// processor is active: the live instance holds the profile in memory and saves
/// it on exit, which would overwrite external profile changes.
pub(crate) fn acquire_profile_writer() -> Result<instance::InstanceGuard> {
    instance::acquire(instance::INSTANCE_MUTEX_NAME)?.ok_or_else(|| {
        anyhow::anyhow!(
            "Microphone Utilities is already running; stop it before modifying the profile, or live-label with `send me` / `send not-me`"
        )
    })
}

/// Resolve profile path, settings path, and effective configuration (settings file + CLI overrides).
fn resolve_config(cli: &Cli) -> Result<(PathBuf, PathBuf, Config)> {
    let profile_path = config::resolve_profile_path(cli.profile.clone())?;
    let settings_path = config::settings_path(&profile_path);
    let mut cfg = Config::load(&settings_path)?;
    cfg.apply_cli(cli);
    if cli.save_settings {
        // Save under the shared settings lock and apply the CLI overrides to
        // the latest file so concurrent processor/GUI edits are not lost.
        cfg = Config::update_settings(&settings_path, |disk| disk.apply_cli(cli))?;
        if !cli.quiet {
            println!("Saved settings to {}", settings_path.display());
        }
    }
    Ok((profile_path, settings_path, cfg))
}

#[cfg(all(windows, feature = "gui"))]
fn setup_windows_stdio(has_args: bool) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
        STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    unsafe fn open_device(name: &str, access: u32) -> HANDLE {
        let wide: Vec<u16> = std::ffi::OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        CreateFileW(
            wide.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    }
    unsafe fn has_handle(which: u32) -> bool {
        let h = GetStdHandle(which);
        !h.is_null() && h != INVALID_HANDLE_VALUE
    }
    unsafe {
        let attached = has_args && AttachConsole(ATTACH_PARENT_PROCESS) != 0;
        if attached {
            // CLI mode from a terminal: print to that terminal.
            if !has_handle(STD_OUTPUT_HANDLE) {
                let h = open_device("CONOUT$", GENERIC_READ | GENERIC_WRITE);
                if h != INVALID_HANDLE_VALUE {
                    SetStdHandle(STD_OUTPUT_HANDLE, h);
                }
            }
            if !has_handle(STD_ERROR_HANDLE) {
                let h = open_device("CONOUT$", GENERIC_READ | GENERIC_WRITE);
                if h != INVALID_HANDLE_VALUE {
                    SetStdHandle(STD_ERROR_HANDLE, h);
                }
            }
            if !has_handle(STD_INPUT_HANDLE) {
                let h = open_device("CONIN$", GENERIC_READ | GENERIC_WRITE);
                if h != INVALID_HANDLE_VALUE {
                    SetStdHandle(STD_INPUT_HANDLE, h);
                }
            }
        } else {
            // App/tray mode with no terminal: send stray library prints to NUL
            // so a missing console handle can never fail a write.
            if !has_handle(STD_OUTPUT_HANDLE) {
                let h = open_device("NUL", GENERIC_WRITE);
                if h != INVALID_HANDLE_VALUE {
                    SetStdHandle(STD_OUTPUT_HANDLE, h);
                }
            }
            if !has_handle(STD_ERROR_HANDLE) {
                let h = open_device("NUL", GENERIC_WRITE);
                if h != INVALID_HANDLE_VALUE {
                    SetStdHandle(STD_ERROR_HANDLE, h);
                }
            }
            if !has_handle(STD_INPUT_HANDLE) {
                let h = open_device("NUL", GENERIC_READ);
                if h != INVALID_HANDLE_VALUE {
                    SetStdHandle(STD_INPUT_HANDLE, h);
                }
            }
        }
    }
}

#[cfg(all(windows, feature = "gui"))]
fn native_message_box(title: &str, text: &str, is_error: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let body = wide(text);
    let caption = wide(title);
    let icon = if is_error { MB_ICONERROR } else { MB_ICONINFORMATION };
    unsafe {
        MessageBoxW(std::ptr::null_mut(), body.as_ptr(), caption.as_ptr(), MB_OK | icon);
    }
}

fn main() -> Result<()> {
    #[cfg(all(windows, feature = "gui"))]
    let no_args = std::env::args_os().len() <= 1;
    #[cfg(all(windows, feature = "gui"))]
    setup_windows_stdio(!no_args);

    // The installed Windows app is a real windowed application: double-clicking
    // the EXE or a shortcut opens the native app directly, with no terminal.
    #[cfg(all(windows, feature = "gui"))]
    if no_args {
        let result = (|| -> Result<()> {
            let profile_path = config::resolve_profile_path(None)?;
            if update::apply_pending_on_startup(&profile_path) {
                return Ok(());
            }
            gui::run(profile_path)
        })();
        if let Err(e) = &result {
            native_message_box(
                "Microphone Utilities",
                &format!("Microphone Utilities could not start:\n{:#}", e),
                true,
            );
        }
        return result;
    }

    let cli = Cli::parse();

    if cli.service_run {
        return service::run_service();
    }

    if cli.cleanup_autostart {
        let profile_path = config::resolve_profile_path(cli.profile.clone())?;
        let _ = autostart::uninstall_silent();
        update::discard_pending(&profile_path);
        return Ok(());
    }

    if cli.uninstall {
        let profile_path = config::resolve_profile_path(cli.profile.clone())?;
        let mode = if cli.keep_files {
            uninstall::RemoveMode::Keep
        } else if cli.remove_files {
            uninstall::RemoveMode::Remove
        } else {
            uninstall::RemoveMode::Ask
        };
        uninstall::run(&profile_path, mode)?;
        return Ok(());
    }
    if cli.uninstall_autostart {
        autostart::uninstall()?;
        return Ok(());
    }
    if cli.install_autostart {
        let profile_path = config::resolve_profile_path(cli.profile.clone())?;
        let now = features::now_unix();
        features::require_installed(&profile_path, "autostart")?;
        let mode = if cli.autostart_tray {
            autostart::StartupMode::Tray
        } else {
            autostart::StartupMode::Core
        };
        autostart::install_mode(mode)?;
        features::mark_features_used(&profile_path, &["autostart"], now)?;
        return Ok(());
    }
    if cli.tray_helper {
        #[cfg(feature = "tray")]
        {
            let profile_path = config::resolve_profile_path(cli.profile.clone())?;
            tray::run_tray_helper(profile_path, cli.autostarted, cli.log_file.clone())?;
            return Ok(());
        }
        #[cfg(not(feature = "tray"))]
        {
            anyhow::bail!("the tray helper is only available in builds with the 'tray' feature");
        }
    }
    if cli.daemon
        && matches!(cli.command, None | Some(Command::Run))
        && autostart::detach(cli.log_file.as_deref())?
    {
        return Ok(());
    }

    let profile_path = config::resolve_profile_path(cli.profile.clone())?;
    let now = features::now_unix();

    // Apply a staged update before audio/IPC start. The generated helper waits
    // for this process to exit, swaps the executable, and starts it again.
    if matches!(&cli.command, None | Some(Command::Run))
        && update::apply_pending_on_startup(&profile_path)
    {
        return Ok(());
    }

    match cli.command.clone().unwrap_or(Command::Run) {
        Command::ListDevices => {
            audio::list_devices()?;
        }
        Command::Enroll { seconds, sample_out } => {
            features::require_installed(&profile_path, "voice-isolation")?;
            let _instance = acquire_profile_writer()?;
            let (_, _, mut cfg) = resolve_config(&cli)?;
            let feature_state = FeatureState::load_or_default(&profile_path, now)?;
            features::apply_gates(&mut cfg, &feature_state);
            let mut profile = VoiceProfile::load_or_default(&profile_path)?;
            audio::enroll(cfg.input.as_deref(), &cfg, &mut profile, seconds, sample_out)?;
            profile.save(&profile_path)?;
            features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
            println!("Profile saved to {}", profile_path.display());
        }
        Command::Label { file, as_ } => {
            features::require_installed(&profile_path, "voice-isolation")?;
            let _instance = acquire_profile_writer()?;
            let mut profile = VoiceProfile::load_or_default(&profile_path)?;
            // Use the same FFT geometry as live processing so labeled frames
            // match the features the live isolator extracts.
            let (_, _, mut cfg) = resolve_config(&cli)?;
            let feature_state = FeatureState::load_or_default(&profile_path, now)?;
            features::apply_gates(&mut cfg, &feature_state);
            let (label_is_me, name) = match as_ {
                LabelKind::Me => (true, "me"),
                LabelKind::NotMe => (false, "not-me"),
            };
            profile.learn_from_wav_with_config(&file, label_is_me, &cfg)?;
            profile.save(&profile_path)?;
            features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
            println!("Learned sample as '{}' and updated profile at {}", name, profile_path.display());
        }
        Command::ProfileInfo => {
            let profile = VoiceProfile::load_or_default(&profile_path)?;
            println!("{}", profile.summary(&profile_path));
        }
        Command::Profile { action } => match action {
            ProfileAction::Score { file, json, csv } => {
                let (_, _, mut cfg) = resolve_config(&cli)?;
                let feature_state = FeatureState::load_or_default(&profile_path, now)?;
                features::apply_gates(&mut cfg, &feature_state);
                let profile = VoiceProfile::load_or_default(&profile_path)?;
                run_profile_score(&profile, &profile_path, &file, &cfg, json, csv)?;
            }
            ProfileAction::Compare { a, b, json } => {
                run_profile_compare(&profile_path, &a, &b, json)?;
            }
            ProfileAction::Export { file } => {
                if !profile_path.exists() {
                    anyhow::bail!(
                        "no voice profile found at {}; enroll or import one first",
                        profile_path.display()
                    );
                }
                let profile = VoiceProfile::load(&profile_path)?;
                let backup = config::backup_file(&file)?;
                profile.export_to(&file)?;
                println!(
                    "Exported voice profile ({} me frames, {} not-me frames) to {}",
                    profile.me_count,
                    profile.not_me_count,
                    file.display()
                );
                if let Some(b) = backup {
                    println!("Existing file backed up to {}", b.display());
                }
            }
            ProfileAction::Import { file } => {
                features::require_installed(&profile_path, "voice-isolation")?;
                let _instance = acquire_profile_writer()?;
                let imported = VoiceProfile::load(&file)
                    .with_context(|| format!("failed to read profile to import from {}", file.display()))?;
                let same = match (std::fs::canonicalize(&file), std::fs::canonicalize(&profile_path)) {
                    (Ok(a), Ok(b)) => a == b,
                    _ => file == profile_path,
                };
                if same {
                    anyhow::bail!("source and destination profile are the same file: {}", file.display());
                }
                let backup = VoiceProfile::backup_existing(&profile_path)?;
                imported.save(&profile_path)?;
                features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
                println!(
                    "Imported voice profile ({} me frames, {} not-me frames) to {}",
                    imported.me_count,
                    imported.not_me_count,
                    profile_path.display()
                );
                if let Some(b) = backup {
                    println!("Previous profile backed up to {}", b.display());
                }
            }
            ProfileAction::Reset => {
                features::require_installed(&profile_path, "voice-isolation")?;
                let _instance = acquire_profile_writer()?;
                let backup = VoiceProfile::backup_existing(&profile_path)?;
                VoiceProfile::default().save(&profile_path)?;
                features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
                println!("Reset voice profile to untrained default at {}", profile_path.display());
                if let Some(b) = backup {
                    println!("Previous profile backed up to {}", b.display());
                }
            }
            ProfileAction::Migrate { file } => {
                features::require_installed(&profile_path, "voice-isolation")?;
                let _instance = acquire_profile_writer()?;
                let target = file.unwrap_or_else(|| profile_path.clone());
                if !target.exists() {
                    anyhow::bail!("no voice profile found to migrate at {}", target.display());
                }
                let profile = VoiceProfile::load(&target)
                    .with_context(|| format!("failed to read profile to migrate from {}", target.display()))?;
                let backup = VoiceProfile::backup_existing(&target)?;
                profile.save(&target)?;
                features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
                println!(
                    "Migrated voice profile to schema v{} ({} bins, embedded checksum) at {}",
                    profile.version,
                    profile.feature_bins,
                    target.display()
                );
                if let Some(b) = backup {
                    println!("Previous profile backed up to {}", b.display());
                }
            }
            ProfileAction::Save { name } => {
                features::require_installed(&profile_path, "voice-isolation")?;
                let clean = profiles::validate_name(&name)?;
                let live_state = FeatureState::load_or_default(&profile_path, now)?;
                let token_path = config::ipc_token_path(&profile_path);
                let routed_live = live_state.is_installed("ipc-control")
                    && token_path.exists()
                    && ipc::request_command(
                        &["profile-save".to_string(), clean.clone()],
                        &token_path,
                        cli.token.as_deref(),
                    )
                    .is_ok();
                if routed_live {
                    features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
                    println!(
                        "Saved active live profile as '{}' and set it as the active profile",
                        clean
                    );
                } else {
                    let _instance = acquire_profile_writer()?;
                    let saved = profiles::save_named(&profile_path, &clean)?;
                    let settings_path = config::settings_path(&profile_path);
                    if let Err(e) = Config::update_settings(&settings_path, |cfg| {
                        cfg.profile_name = saved.name.clone();
                    }) {
                        eprintln!(
                            "[Microphone Utilities] warning: saved profile '{}' but could not update settings.toml: {:#}",
                            saved.name, e
                        );
                    }
                    println!(
                        "Saved active profile as '{}' ({} me frames, {} not-me frames)",
                        saved.name, saved.me_count, saved.not_me_count
                    );
                }
            }
            ProfileAction::Use { name } => {
                features::require_installed(&profile_path, "voice-isolation")?;
                let clean = profiles::validate_name(&name)?;
                let live_state = FeatureState::load_or_default(&profile_path, now)?;
                let token_path = config::ipc_token_path(&profile_path);
                let routed_live = live_state.is_installed("ipc-control")
                    && token_path.exists()
                    && ipc::request_command(
                        &["profile".to_string(), clean.clone()],
                        &token_path,
                        cli.token.as_deref(),
                    )
                    .is_ok();
                if routed_live {
                    features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
                    println!("Activated profile '{}' on the running processor", clean);
                } else {
                    let _instance = acquire_profile_writer()?;
                    let profile = profiles::use_named(&profile_path, &clean)?;
                    let settings_path = config::settings_path(&profile_path);
                    if let Err(e) = Config::update_settings(&settings_path, |cfg| {
                        cfg.profile_name = clean.clone();
                    }) {
                        eprintln!(
                            "[Microphone Utilities] warning: activated profile '{}' but could not update settings.toml: {:#}",
                            clean, e
                        );
                    }
                    features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
                    println!(
                        "Activated profile '{}' ({} me frames, {} not-me frames) at {}",
                        clean,
                        profile.me_count,
                        profile.not_me_count,
                        profile_path.display()
                    );
                }
            }
            ProfileAction::List => {
                let list = profiles::list(&profile_path)?;
                if list.is_empty() {
                    println!("No named profiles saved yet. Use `microphone-utilities profile save NAME`.");
                } else {
                    println!("Named profiles ({}):", list.len());
                    for p in list {
                        println!(
                            "  - {} ({}me: {} frames, not-me: {} frames)",
                            p.name,
                            if p.trained { "" } else { "untrained, " },
                            p.me_count,
                            p.not_me_count
                        );
                    }
                }
            }
            ProfileAction::Remove { name } => {
                let clean = profiles::validate_name(&name)?;
                profiles::remove_named(&profile_path, &clean)?;
                let settings_path = config::settings_path(&profile_path);
                if let Ok(cfg) = Config::load(&settings_path) {
                    if cfg.profile_name.eq_ignore_ascii_case(&clean) {
                        if let Err(e) = Config::update_settings(&settings_path, |cfg| {
                            cfg.profile_name = "default".to_string();
                        }) {
                            eprintln!(
                                "[Microphone Utilities] removed profile '{}' but could not reset the active profile name: {:#}",
                                clean, e
                            );
                        } else {
                            println!(
                                "Removed named profile '{}' (the active profile data is still loaded as the default profile)",
                                clean
                            );
                        }
                        return Ok(());
                    }
                }
                println!("Removed named profile '{}'", clean);
            }
        },
        Command::Bench { dir, json, csv, seconds } => {
            features::require_installed(&profile_path, "offline-processing")?;
            if csv {
                print!("{}", bench::run_bench_csv(dir.as_deref(), seconds)?);
            } else {
                bench::run_bench(dir.as_deref(), json, seconds)?;
            }
        }
        Command::Service { action } => match action {
            ServiceAction::Install => service::install()?,
            ServiceAction::Uninstall => service::uninstall()?,
            ServiceAction::Status => service::status()?,
        },
        Command::Settings { json, check, path, export, import, reset } => {
            // Run the checker BEFORE resolving the full config so a parse error
            // is reported by the check summary instead of failing inside
            // Config::load with a bare error. With `--json --check`, print the
            // check result first and then the effective JSON if it passed.
            if path {
                print_settings_paths(&profile_path);
            } else if reset {
                let settings_path = config::settings_path(&profile_path);
                let backup = config::backup_file(&settings_path)?;
                Config::default().write_clean(&settings_path)?;
                println!("Reset settings to built-in defaults at {}", settings_path.display());
                if let Some(b) = backup {
                    println!("Previous settings backed up to {}", b.display());
                }
            } else if let Some(src) = import {
                let settings_path = config::settings_path(&profile_path);
                let msg = import_settings_file(&settings_path, &src)?;
                println!("{}", msg);
            } else if let Some(dest) = export {
                let (_, _, cfg) = resolve_config(&cli)?;
                config::export_settings_file(&dest, &cfg)?;
                println!("Exported effective settings to {}", dest.display());
            } else {
                let mut ran_check = false;
                if check {
                    let path = config::settings_path(&profile_path);
                    let failed = check_settings_file(&path)?;
                    if failed {
                        std::process::exit(1);
                    }
                    ran_check = true;
                }
                if json || !ran_check {
                    let (_, path, cfg) = resolve_config(&cli)?;
                    if json {
                        println!("{}", config_to_json(&cfg));
                    } else {
                        println!("Settings file: {}", path.display());
                        println!("Profile file : {}", profile_path.display());
                        println!("Features file: {}", features::state_path(&profile_path).display());
                        println!("{}", toml::to_string_pretty(&cfg)?);
                    }
                }
            }
        }
        Command::Info { json } => {
            print_info(&profile_path, json);
        }
        Command::Noise { action } => {
            run_noise(&profile_path, &cli, action.unwrap_or(NoiseAction::Status { json: false }))?;
        }
        Command::Models { action } => {
            run_models(&profile_path, &cli, action.unwrap_or(ModelAction::Info { json: false }))?;
        }
        Command::Doctor { json } => {
            run_doctor(&profile_path, json)?;
        }
        Command::Install { only, ui, no_open } => {
            if ui {
                run_feature_ui(profile_path, "install", no_open)?;
            } else {
                let ids = if only.is_empty() { features::available_ids() } else { only };
                let msg = features::set_installed_features(&profile_path, &ids, now)?;
                println!("{}", msg);
                let state = FeatureState::load_or_default(&profile_path, now)?;
                println!("Installed feature ids: {}", state.installed.join(", "));
                println!("Feature state saved to {}", features::state_path(&profile_path).display());
                println!("Open the Feature Manager any time with `microphone-utilities features manage`.");
            }
        }
        Command::Features { action } => match action.unwrap_or(FeaturesAction::List { json: false }) {
            FeaturesAction::List { json } => {
                let state = FeatureState::load_or_default(&profile_path, now)?;
                if json {
                    println!("{}", features::state_json(&profile_path, "list", now)?);
                } else {
                    print!("{}", features::format_state_summary(&profile_path, &state, now));
                }
            }
            FeaturesAction::Explain { id } => {
                let state = FeatureState::load_or_default(&profile_path, now)?;
                print!("{}", features::explain_feature(id.as_deref(), &profile_path, &state, now)?);
            }
            FeaturesAction::Audit { fix } => {
                let msg = features::audit_features_file(&profile_path, now, fix)?;
                print!("{}", msg);
            }
            FeaturesAction::Install { features: ids } => {
                let msg = features::install_features(&profile_path, &ids, now)?;
                println!("{}", msg);
                let state = FeatureState::load_or_default(&profile_path, now)?;
                print!("{}", features::format_state_summary(&profile_path, &state, now));
            }
            FeaturesAction::Uninstall { features: ids } => {
                let msg = features::uninstall_features(&profile_path, &ids, now)?;
                println!("{}", msg);
                let state = FeatureState::load_or_default(&profile_path, now)?;
                print!("{}", features::format_state_summary(&profile_path, &state, now));
            }
            FeaturesAction::Recommend { days, off, on, never, clear_never, reset_usage, json } => {
                let enabled = if off {
                    Some(false)
                } else if on {
                    Some(true)
                } else {
                    None
                };
                let never_list = if clear_never {
                    Some(Vec::new())
                } else if !never.is_empty() {
                    Some(never)
                } else {
                    None
                };
                if !json && (enabled.is_some() || never_list.is_some() || reset_usage) {
                    let msg = features::update_recommendation_settings(
                        &profile_path,
                        enabled,
                        None,
                        never_list,
                        reset_usage,
                        now,
                    )?;
                    println!("{}", msg);
                } else if enabled.is_some() || never_list.is_some() || reset_usage {
                    features::update_recommendation_settings(
                        &profile_path,
                        enabled,
                        None,
                        never_list,
                        reset_usage,
                        now,
                    )?;
                }
                let state = FeatureState::load_or_default(&profile_path, now)?;
                if json {
                    println!("{}", recommendation_json(&state, now, days));
                } else {
                    print_recommendation_list(&state, now, days);
                }
            }
            FeaturesAction::Manage { no_open } => {
                run_feature_ui(profile_path, "manage", no_open)?;
            }
        },
        Command::Manage { no_open } => {
            run_feature_ui(profile_path, "manage", no_open)?;
        }
        Command::Send { args } => {
            features::require_installed(&profile_path, "ipc-control")?;
            ipc::send_command(&args, &config::ipc_token_path(&profile_path), cli.token.as_deref())?;
            features::mark_features_used(&profile_path, &["ipc-control"], now)?;
        }
        Command::Process { in_file, out_file, recursive, csv } => {
            features::require_installed(&profile_path, "offline-processing")?;
            let (_, _, mut cfg) = resolve_config(&cli)?;
            let feature_state = FeatureState::load_or_default(&profile_path, now)?;
            features::apply_gates(&mut cfg, &feature_state);
            let mut used: Vec<&str> = vec!["offline-processing"];
            if cfg.auto_level && feature_state.is_installed("auto-level") {
                used.push("auto-level");
            }
            if cfg.presence && feature_state.is_installed("stereo-presence") {
                used.push("stereo-presence");
            }
            if cfg.isolation > 0.0 && feature_state.is_installed("voice-isolation") {
                used.push("voice-isolation");
            }
            let profile = VoiceProfile::load_or_default(&profile_path)?;
            if in_file.is_dir() {
                let summary = audio::process_wav_directory_with(
                    &in_file,
                    &out_file,
                    &profile,
                    cfg,
                    audio::BatchOptions {
                        recursive,
                        quiet: csv,
                    },
                )?;
                if csv {
                    print!("{}", summary.to_csv());
                } else {
                    println!(
                        "Batch complete: {}/{} files processed into {}",
                        summary.succeeded,
                        summary.total,
                        out_file.display()
                    );
                }
                if !summary.failed.is_empty() {
                    for (file, err) in &summary.failed {
                        eprintln!("  failed: {} ({})", file.display(), err);
                    }
                    anyhow::bail!("{} of {} files failed in batch processing", summary.failed.len(), summary.total);
                }
                // Only mark offline processing/features as used when the whole
                // batch succeeded.
                features::mark_features_used(&profile_path, &used, now)?;
            } else {
                let effective_out = if out_file.is_dir() {
                    audio::unique_batch_output_path(&out_file, &in_file)
                } else {
                    out_file
                };
                match audio::process_wav_with_options(&in_file, &effective_out, &profile, cfg, csv) {
                    Ok(()) => {
                        if csv {
                            let summary = audio::BatchSummary {
                                total: 1,
                                succeeded: 1,
                                failed: Vec::new(),
                                processed: vec![(in_file.clone(), effective_out.clone())],
                            };
                            print!("{}", summary.to_csv());
                        }
                        features::mark_features_used(&profile_path, &used, now)?;
                    }
                    Err(e) => {
                        if csv {
                            let summary = audio::BatchSummary {
                                total: 1,
                                succeeded: 0,
                                failed: vec![(in_file.clone(), format!("{:#}", e))],
                                processed: Vec::new(),
                            };
                            print!("{}", summary.to_csv());
                        }
                        return Err(e);
                    }
                }
            }
        }
        Command::Calibrate => {
            features::require_installed(&profile_path, "calibration")?;
            let _instance = acquire_profile_writer()?;
            let (_, _, mut cfg) = resolve_config(&cli)?;
            let feature_state = FeatureState::load_or_default(&profile_path, now)?;
            features::apply_gates(&mut cfg, &feature_state);
            let mut profile = VoiceProfile::load_or_default(&profile_path)?;
            let input = cfg.input.clone();
            calibrate::run_calibrate(input.as_deref(), cfg, &mut profile, &profile_path)?;
            features::mark_features_used(&profile_path, &["calibration"], now)?;
        }
        Command::Update { action } => {
            features::require_installed(&profile_path, "auto-update")?;
            match action.unwrap_or(UpdateAction::Status) {
                UpdateAction::Check => {
                    let msg = update::check_blocking(&profile_path)?;
                    println!("{}", msg);
                }
                UpdateAction::Install => {
                    if !update::has_newer_staged_update(&profile_path) {
                        let msg = update::check_blocking(&profile_path)?;
                        println!("{}", msg);
                    }
                    if !update::has_newer_staged_update(&profile_path) {
                        // Nothing newer to install: leave any running processor alone.
                        println!("No newer update is ready to install.");
                    } else {
                        // A running processor keeps the executable locked. Ask it
                        // to stop and wait for its instance mutex before scheduling
                        // the swap helper.
                        let _processor_guard = stop_processor_for_update(&profile_path)?;
                        if update::apply_pending_after_exit(&profile_path, true)? {
                            let version = update::staged_update(&profile_path)
                                .map(|s| s.version)
                                .unwrap_or_default();
                            println!("Installing update v{} and restarting Microphone Utilities...", version);
                        } else {
                            println!("No newer update is ready to install.");
                        }
                        drop(_processor_guard);
                    }
                }
                UpdateAction::Status => {
                    print!("{}", update::format_status(&profile_path));
                }
                UpdateAction::Mode { timing } => {
                    let settings = config::settings_path(&profile_path);
                    Config::update_settings(&settings, |cfg| {
                        cfg.update_mode = timing.as_str().to_string();
                    })?;
                    println!("Update install timing set to '{}'.", timing.as_str());
                }
            }
            features::mark_features_used(&profile_path, &["auto-update"], now)?;
        }
        Command::Ui => {
            #[cfg(all(feature = "gui", windows))]
            {
                if update::apply_pending_on_startup(&profile_path) {
                    return Ok(());
                }
                gui::run(profile_path)?;
            }
            #[cfg(not(all(feature = "gui", windows)))]
            {
                let _ = profile_path;
                anyhow::bail!(
                    "the native UI is available in the Windows build with the 'gui' feature enabled"
                );
            }
        }
        Command::Run => {
            run_processor(cli, profile_path)?;
        }
    }

    Ok(())
}

fn json_escape_text(s: &str) -> String {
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

fn json_opt(v: &Option<String>) -> String {
    match v {
        Some(s) => format!("\"{}\"", json_escape_text(s)),
        None => "null".to_string(),
    }
}

/// Serialize the effective settings as pretty JSON (`settings --json`).
fn config_to_json(cfg: &Config) -> String {
    let b = |v: bool| if v { "true" } else { "false" };
    format!(
        concat!(
            "{{\n",
            "  \"gain_db\": {:.2},\n  \"target_dbfs\": {:.2},\n  \"auto_level\": {},\n  \"isolation\": {:.2},\n",
            "  \"presence\": {},\n  \"presence_strength\": {:.2},\n  \"spatial_itd_us\": {:.1},\n  \"noise_floor_dbfs\": {:.1},\n",
            "  \"max_agc_gain_db\": {:.1},\n  \"limiter_dbfs\": {:.2},\n  \"fft_len\": {},\n  \"hop\": {},\n",
            "  \"adaptive_noise_floor\": {},\n  \"adaptive_noise_strength\": {:.2},\n  \"adaptive_noise_attack\": {:.3},\n",
            "  \"transient_suppression\": {},\n  \"true_peak_limiter\": {},\n  \"auto_update\": {},\n  \"update_mode\": \"{}\",\n",
            "  \"input\": {},\n  \"output\": {},\n  \"theme\": \"{}\",\n  \"accent\": \"{}\",\n  \"icon_accent\": \"{}\",\n",
            "  \"custom_bg\": \"{}\",\n  \"custom_card\": \"{}\",\n  \"close_to_tray\": {},\n  \"profile_name\": \"{}\",\n",
            "  \"language\": \"{}\",\n  \"setup_choice\": \"{}\",\n  \"ml_enabled\": {},\n  \"ml_strength\": {:.2},\n  \"ml_model\": {},\n",
            "  \"neural_vad\": {},\n  \"vad_model\": {},\n  \"aec_enabled\": {},\n  \"aec_taps\": {},\n  \"loopback_reference\": {}\n}}"
        ),
        cfg.gain_db, cfg.target_dbfs, b(cfg.auto_level), cfg.isolation,
        b(cfg.presence), cfg.presence_strength, cfg.spatial_itd_us, cfg.noise_floor_dbfs,
        cfg.max_agc_gain_db, cfg.limiter_dbfs, cfg.fft_len, cfg.hop,
        b(cfg.adaptive_noise_floor), cfg.adaptive_noise_strength, cfg.adaptive_noise_attack,
        b(cfg.transient_suppression), b(cfg.true_peak_limiter), b(cfg.auto_update),
        json_escape_text(&cfg.update_mode),
        json_opt(&cfg.input), json_opt(&cfg.output), json_escape_text(&cfg.theme),
        json_escape_text(&cfg.accent), json_escape_text(&cfg.icon_accent),
        json_escape_text(&cfg.custom_bg), json_escape_text(&cfg.custom_card), b(cfg.close_to_tray),
        json_escape_text(&cfg.profile_name), json_escape_text(&cfg.language),
        json_escape_text(&cfg.setup_choice), b(cfg.ml_enabled),
        cfg.ml_strength, json_opt(&cfg.ml_model), b(cfg.neural_vad), json_opt(&cfg.vad_model),
        b(cfg.aec_enabled), cfg.aec_taps, b(cfg.loopback_reference),
    )
}

/// Validate `settings.toml`: parse errors fail, unknown keys and values that
/// had to be clamped/normalized produce warnings. Returns `true` on failure.
fn check_settings_file(path: &std::path::Path) -> Result<bool> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("[PASS] settings: no settings.toml yet; built-in defaults are valid");
            return Ok(false);
        }
        Err(e) => {
            println!("[FAIL] settings: cannot read {}: {}", path.display(), e);
            return Ok(true);
        }
    };
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => {
            println!("[FAIL] settings: parse error in {}: {}", path.display(), e);
            println!("settings check: 0 passed, 0 warnings, 1 failed");
            return Ok(true);
        }
    };
    let raw: Config = match toml::from_str(&text) {
        Ok(c) => c,
        Err(e) => {
            println!("[FAIL] settings: invalid value type: {}", e);
            println!("settings check: 0 passed, 0 warnings, 1 failed");
            return Ok(true);
        }
    };
    let mut clean = raw.clone();
    clean.sanitize();
    let raw_table = toml::to_string(&raw).ok().and_then(|s| s.parse::<toml::Table>().ok()).unwrap_or_default();
    let clean_table = toml::to_string(&clean).ok().and_then(|s| s.parse::<toml::Table>().ok()).unwrap_or_default();
    let mut changed: Vec<String> = Vec::new();
    for (k, v) in &raw_table {
        if clean_table.get(k) != Some(v) {
            changed.push(k.clone());
        }
    }
    let known: Vec<String> = toml::to_string(&Config::default())
        .ok()
        .and_then(|s| s.parse::<toml::Table>().ok())
        .map(|t| t.keys().cloned().collect())
        .unwrap_or_default();
    let unknown: Vec<String> = table.keys().filter(|k| !known.contains(k)).cloned().collect();
    let mut warnings = 0usize;
    let mut passed = 1usize; // parse ok
    println!("[PASS] settings: {} parses as TOML", path.display());
    if changed.is_empty() {
        passed += 1;
        println!("[PASS] settings: all values are within range");
    } else {
        warnings += 1;
        println!(
            "[WARN] settings: {} value(s) were clamped or normalized: {}",
            changed.len(),
            changed.join(", ")
        );
    }
    if unknown.is_empty() {
        passed += 1;
        println!("[PASS] settings: no unknown keys");
    } else {
        warnings += 1;
        println!("[WARN] settings: unknown keys are kept untouched: {}", unknown.join(", "));
    }
    println!("settings check: {} passed, {} warning(s), 0 failed", passed, warnings);
    Ok(false)
}

/// Per-file score summary used by `profile score` (text, JSON, CSV).
#[derive(Debug, Clone)]
struct ScoreReport {
    file: String,
    profile_path: String,
    trained: bool,
    pitch_known: bool,
    sample_rate: u32,
    duration_seconds: f32,
    frames_scored: usize,
    frames_skipped: usize,
    p10: f32,
    p50: f32,
    p90: f32,
    mean: f32,
    spectral_p50: f32,
    in_range: usize,
    out_range: usize,
    unknown_pitch: usize,
    pass80: usize,
    pass50: usize,
    low20: usize,
    verdict: String,
    profile_version: u32,
    me_count: u64,
    not_me_count: u64,
    pmin: f32,
    pmax: f32,
}

fn score_pct(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (((sorted.len() - 1) as f32) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn score_mean(v: &[f32]) -> f32 {
    if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 }
}

/// Score one WAV file against `profile` using the configured DSP geometry.
fn score_wav(
    profile: &VoiceProfile,
    profile_path: &std::path::Path,
    file: &std::path::Path,
    cfg: &Config,
) -> Result<ScoreReport> {
    let (samples, rate) = profile::read_wav_mono(file)
        .with_context(|| format!("failed to read WAV {}", file.display()))?;
    if samples.is_empty() {
        anyhow::bail!("WAV file {} has no samples", file.display());
    }
    let mut proc = Processor::new(cfg.clone(), profile.clone());
    let fft_len = proc.fft_len();
    let hop = proc.hop();
    if samples.len() < fft_len {
        anyhow::bail!(
            "WAV file {} is shorter than one analysis frame ({} samples; need at least {} at {} Hz)",
            file.display(), samples.len(), fft_len, rate
        );
    }
    let (pmin, pmax) = profile.pitch_range();
    let pitch_known = profile.me_pitch_n >= 10;
    let mut scores: Vec<f32> = Vec::new();
    let mut spectral: Vec<f32> = Vec::new();
    let mut in_range = 0usize;
    let mut out_range = 0usize;
    let mut unknown_pitch = 0usize;
    let mut skipped = 0usize;
    let mut i = 0usize;
    while i + fft_len <= samples.len() {
        if let Some((feat, pitch)) = proc.extract_learning_frame(&samples[i..i + fft_len], rate) {
            let b = profile.score_breakdown(&feat, pitch);
            scores.push(b.score);
            spectral.push(b.spectral);
            match pitch {
                Some(p) if pitch_known => {
                    if p >= pmin && p <= pmax { in_range += 1; } else { out_range += 1; }
                }
                Some(_) => in_range += 1,
                None => unknown_pitch += 1,
            }
        } else {
            skipped += 1;
        }
        i += hop;
    }
    scores.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    spectral.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = scores.len();
    let median = score_pct(&scores, 0.5);
    let pass80 = scores.iter().filter(|&&s| s >= 0.8).count();
    let pass50 = scores.iter().filter(|&&s| s >= 0.5).count();
    let low20 = scores.iter().filter(|&&s| s < 0.2).count();
    let trained = profile.match_ready();
    let verdict = if !trained {
        "profile is not trained yet"
    } else if n == 0 {
        "no voiced frames found (file too quiet or silent)"
    } else if in_range + out_range == 0 {
        "no pitched voice detected (background noise or unvoiced sound)"
    } else if median >= 0.75 {
        "likely your voice"
    } else if median >= 0.40 {
        "mixed or noisy (some frames match)"
    } else {
        "likely not your voice"
    };
    Ok(ScoreReport {
        file: file.display().to_string(),
        profile_path: profile_path.display().to_string(),
        trained,
        pitch_known,
        sample_rate: rate,
        duration_seconds: samples.len() as f32 / rate.max(1) as f32,
        frames_scored: n,
        frames_skipped: skipped,
        p10: score_pct(&scores, 0.1),
        p50: median,
        p90: score_pct(&scores, 0.9),
        mean: score_mean(&scores),
        spectral_p50: score_pct(&spectral, 0.5),
        in_range,
        out_range,
        unknown_pitch,
        pass80,
        pass50,
        low20,
        verdict: verdict.to_string(),
        profile_version: profile.version,
        me_count: profile.me_count,
        not_me_count: profile.not_me_count,
        pmin,
        pmax,
    })
}

fn score_json_pretty(r: &ScoreReport) -> String {
    format!(
        "{{\n  \"file\": \"{}\",\n  \"profile\": \"{}\",\n  \"trained\": {},\n  \"sample_rate\": {},\n  \"duration_seconds\": {:.3},\n  \"frames_scored\": {},\n  \"frames_skipped\": {},\n  \"score\": {{\"p10\": {:.3}, \"p50\": {:.3}, \"p90\": {:.3}, \"mean\": {:.3}}},\n  \"spectral_p50\": {:.3},\n  \"pitch\": {{\"in_range\": {}, \"out_of_range\": {}, \"unknown\": {}}},\n  \"frames_at_least\": {{\"0.8\": {}, \"0.5\": {}, \"below_0.2\": {}}},\n  \"verdict\": \"{}\"\n}}",
        json_escape_text(&r.file),
        json_escape_text(&r.profile_path),
        r.trained, r.sample_rate, r.duration_seconds, r.frames_scored, r.frames_skipped,
        r.p10, r.p50, r.p90, r.mean, r.spectral_p50,
        r.in_range, r.out_range, r.unknown_pitch, r.pass80, r.pass50, r.low20,
        json_escape_text(&r.verdict)
    )
}

fn score_json_compact(r: &ScoreReport) -> String {
    format!(
        "{{\"file\": \"{}\", \"profile\": \"{}\", \"trained\": {}, \"sample_rate\": {}, \"duration_seconds\": {:.3}, \"frames_scored\": {}, \"frames_skipped\": {}, \"score\": {{\"p10\": {:.3}, \"p50\": {:.3}, \"p90\": {:.3}, \"mean\": {:.3}}}, \"spectral_p50\": {:.3}, \"pitch\": {{\"in_range\": {}, \"out_of_range\": {}, \"unknown\": {}}}, \"frames_at_least\": {{\"0.8\": {}, \"0.5\": {}, \"below_0.2\": {}}}, \"verdict\": \"{}\"}}",
        json_escape_text(&r.file),
        json_escape_text(&r.profile_path),
        r.trained, r.sample_rate, r.duration_seconds, r.frames_scored, r.frames_skipped,
        r.p10, r.p50, r.p90, r.mean, r.spectral_p50,
        r.in_range, r.out_range, r.unknown_pitch, r.pass80, r.pass50, r.low20,
        json_escape_text(&r.verdict)
    )
}

fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

fn score_csv_header() -> &'static str {
    "file,sample_rate,duration_seconds,frames_scored,frames_skipped,score_p10,score_p50,score_p90,score_mean,spectral_p50,pitch_in_range,pitch_out_of_range,pitch_unknown,at_least_0_8,at_least_0_5,below_0_2,verdict"
}

fn score_csv_row(r: &ScoreReport) -> String {
    format!(
        "{},{},{:.3},{},{},{:.3},{:.3},{:.3},{:.3},{:.3},{},{},{},{},{},{},{}",
        csv_field(&r.file), r.sample_rate, r.duration_seconds, r.frames_scored, r.frames_skipped,
        r.p10, r.p50, r.p90, r.mean, r.spectral_p50, r.in_range, r.out_range, r.unknown_pitch,
        r.pass80, r.pass50, r.low20, csv_field(&r.verdict)
    )
}

fn print_profile_score_text(r: &ScoreReport) {
    let n = r.frames_scored;
    println!("Profile score for {}", r.file);
    println!("  Profile        : {} (schema v{}, {} me frames, {} not-me frames)", r.profile_path, r.profile_version, r.me_count, r.not_me_count);
    println!("  Status         : {}", if r.trained { "trained" } else { "untrained (enroll your voice first)" });
    if r.pitch_known {
        println!("  Pitch range    : {:.0}-{:.0} Hz", r.pmin, r.pmax);
    }
    println!("  Frames scored  : {} ({} skipped as quiet)", n, r.frames_skipped);
    if n > 0 {
        println!("  Score          : p10={:.2}  median={:.2}  p90={:.2}  mean={:.2}", r.p10, r.p50, r.p90, r.mean);
        println!("  Spectral only  : median={:.2}", r.spectral_p50);
        println!("  Pitch          : {} in range, {} out of range, {} unknown", r.in_range, r.out_range, r.unknown_pitch);
        println!("  Frame shares   : >=0.80: {:.0}%  >=0.50: {:.0}%  <0.20: {:.0}%", 100.0 * r.pass80 as f32 / n as f32, 100.0 * r.pass50 as f32 / n as f32, 100.0 * r.low20 as f32 / n as f32);
    }
    println!("  Verdict        : {}", r.verdict);
}

/// `profile score PATH`: score one WAV file or every WAV file in a folder.
fn run_profile_score(
    profile: &VoiceProfile,
    profile_path: &std::path::Path,
    file: &std::path::Path,
    cfg: &Config,
    json: bool,
    csv: bool,
) -> Result<()> {
    if file.is_dir() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(file)
            .with_context(|| format!("failed to read folder {}", file.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|x| x.to_str())
                        .map(|x| x.eq_ignore_ascii_case("wav"))
                        .unwrap_or(false)
            })
            .collect();
        files.sort();
        if files.is_empty() {
            anyhow::bail!("no WAV files found in {}", file.display());
        }
        let mut reports = Vec::new();
        let mut failed = 0usize;
        for f in &files {
            match score_wav(profile, profile_path, f, cfg) {
                Ok(r) => reports.push(r),
                Err(e) => {
                    failed += 1;
                    eprintln!("[Microphone Utilities] skipping {}: {:#}", f.display(), e);
                }
            }
        }
        if json {
            println!(
                "{{\n  \"profile\": \"{}\",\n  \"files\": [",
                json_escape_text(&profile_path.display().to_string())
            );
            for (idx, r) in reports.iter().enumerate() {
                let comma = if idx + 1 == reports.len() { "" } else { "," };
                println!("    {}{}", score_json_compact(r), comma);
            }
            println!("  ],\n  \"failed\": {}\n}}", failed);
        } else if csv {
            println!("{}", score_csv_header());
            for r in &reports {
                println!("{}", score_csv_row(r));
            }
        } else {
            for r in &reports {
                print_profile_score_text(r);
                println!();
            }
            println!("Batch: {} file(s) scored, {} failed", reports.len(), failed);
        }
        if failed > 0 {
            anyhow::bail!("{} of {} WAV file(s) could not be scored", failed, files.len());
        }
        return Ok(());
    }
    let report = score_wav(profile, profile_path, file, cfg)?;
    if json {
        println!("{}", score_json_pretty(&report));
    } else if csv {
        println!("{}", score_csv_header());
        println!("{}", score_csv_row(&report));
    } else {
        print_profile_score_text(&report);
    }
    Ok(())
}

/// `settings --path`: print every settings/profile data file that the app uses.
fn print_settings_paths(profile_path: &std::path::Path) {
    println!("Settings file      : {}", config::settings_path(profile_path).display());
    println!("Profile file       : {}", profile_path.display());
    println!("Named profiles dir : {}", profiles::profiles_dir(profile_path).display());
    println!("Features file      : {}", features::state_path(profile_path).display());
    println!("Noise profiles     : {}", config::noise_profiles_path(profile_path).display());
    println!("IPC token          : {}", config::ipc_token_path(profile_path).display());
    println!("Debug capture dir  : {}", config::debug_capture_dir(profile_path).display());
}

/// `settings --import FILE`: validate, backup, and atomically replace settings.
fn import_settings_file(
    dest: &std::path::Path,
    src: &std::path::Path,
) -> Result<String> {
    let same = match (std::fs::canonicalize(src), std::fs::canonicalize(dest)) {
        (Ok(a), Ok(b)) => a == b,
        _ => src == dest,
    };
    if same {
        anyhow::bail!("source and destination settings are the same file: {}", src.display());
    }
    let text = std::fs::read_to_string(src)
        .with_context(|| format!("failed to read settings file {} for import", src.display()))?;
    let table: toml::Table = text
        .parse()
        .with_context(|| format!("invalid TOML in {}: import refused", src.display()))?;
    let raw: Config = toml::from_str(&text)
        .with_context(|| format!("invalid setting value in {}: import refused", src.display()))?;
    let mut clean = raw.clone();
    clean.sanitize();
    let raw_table = toml::to_string(&raw).ok().and_then(|s| s.parse::<toml::Table>().ok()).unwrap_or_default();
    let clean_table = toml::to_string(&clean).ok().and_then(|s| s.parse::<toml::Table>().ok()).unwrap_or_default();
    let changed: Vec<String> = raw_table
        .iter()
        .filter(|(k, v)| clean_table.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .collect();
    let known: Vec<String> = toml::to_string(&Config::default())
        .ok()
        .and_then(|s| s.parse::<toml::Table>().ok())
        .map(|t| t.keys().cloned().collect())
        .unwrap_or_default();
    let unknown: Vec<String> = table.keys().filter(|k| !known.contains(k)).cloned().collect();
    let backup = config::backup_file(dest)?;
    clean.save(dest)?;
    let mut msg = format!("Imported settings from {} to {}", src.display(), dest.display());
    if changed.is_empty() {
        msg.push_str(" (all values in range)");
    } else {
        msg.push_str(&format!(" ({} value(s) clamped/normalized: {})", changed.len(), changed.join(", ")));
    }
    if !unknown.is_empty() {
        msg.push_str(&format!("; unknown keys ignored: {}", unknown.join(", ")));
    }
    if let Some(b) = backup {
        msg.push_str(&format!(". Previous settings backed up to {}", b.display()));
    }
    Ok(msg)
}

/// Compiled capabilities for `info`/`doctor`.
fn compiled_capabilities() -> Vec<&'static str> {
    let mut caps: Vec<&'static str> = Vec::new();
    if cfg!(feature = "ml") { caps.push("ml"); }
    if cfg!(feature = "gui") { caps.push("gui"); }
    if cfg!(feature = "tray") { caps.push("tray"); }
    if cfg!(windows) { caps.push("windows"); }
    if caps.is_empty() { caps.push("core"); }
    caps
}

/// `info`: version, build capabilities, platform, and data paths.
fn print_info(profile_path: &std::path::Path, json: bool) {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let caps = compiled_capabilities();
    let settings = config::settings_path(profile_path);
    let features_path = features::state_path(profile_path);
    let noise_path = config::noise_profiles_path(profile_path);
    let token_path = config::ipc_token_path(profile_path);
    let debug_dir = config::debug_capture_dir(profile_path);
    let install_kind = install_kind_marker(&exe);
    if json {
        println!(
            "{{\n  \"version\": \"{}\",\n  \"os\": \"{}\",\n  \"arch\": \"{}\",\n  \"capabilities\": [{}],\n  \"executable\": \"{}\",\n  \"install_kind\": \"{}\",\n  \"profile\": \"{}\",\n  \"settings\": \"{}\",\n  \"features\": \"{}\",\n  \"noise_profiles\": \"{}\",\n  \"ipc_token\": \"{}\",\n  \"debug_capture_dir\": \"{}\"\n}}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            caps.iter().map(|c| format!("\"{}\"", c)).collect::<Vec<_>>().join(", "),
            json_escape_text(&exe),
            install_kind,
            json_escape_text(&profile_path.display().to_string()),
            json_escape_text(&settings.display().to_string()),
            json_escape_text(&features_path.display().to_string()),
            json_escape_text(&noise_path.display().to_string()),
            json_escape_text(&token_path.display().to_string()),
            json_escape_text(&debug_dir.display().to_string()),
        );
    } else {
        println!("Microphone Utilities v{}", env!("CARGO_PKG_VERSION"));
        println!("  OS / arch    : {} / {}", std::env::consts::OS, std::env::consts::ARCH);
        println!("  Capabilities : {}", caps.join(", "));
        println!("  Executable   : {}", exe);
        println!("  Install kind : {}", install_kind);
        println!("  Profile      : {}", profile_path.display());
        println!("  Settings     : {}", settings.display());
        println!("  Features     : {}", features_path.display());
        println!("  Noise        : {}", noise_path.display());
        println!("  IPC token    : {}", token_path.display());
        println!("  Debug dir    : {}", debug_dir.display());
    }
}

/// Classify the `.mu-install` marker text: the MSI writes `msi`; the setup
/// EXE writes `<version>#<pid>-<nanos>`; bare `setup` is also accepted.
fn classify_install_marker(kind: &str) -> &'static str {
    let k = kind.trim();
    let lower = k.to_ascii_lowercase();
    if lower == "msi" || lower.starts_with("msi#") || lower.contains("#msi") {
        "msi"
    } else if lower == "setup"
        || lower.starts_with("setup#")
        || lower.contains("#setup")
        || k.contains('#')
    {
        "setup"
    } else if !k.is_empty() {
        "installed"
    } else {
        "portable/development"
    }
}

/// Read the `.mu-install` marker beside the executable (`msi`, `setup`, or portable).
fn install_kind_marker(exe: &str) -> &'static str {
    let _ = exe;
    let marker = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(".mu-install")));
    match marker.and_then(|m| std::fs::read_to_string(m).ok()) {
        Some(kind) => classify_install_marker(&kind),
        None => "portable/development",
    }
}

/// `noise status|reset`: inspect or remove saved per-device noise floors.
fn run_noise(profile_path: &std::path::Path, cli: &Cli, action: NoiseAction) -> Result<()> {
    let path = config::noise_profiles_path(profile_path);
    let now = features::now_unix();
    let mut cfg = Config::load(&config::settings_path(profile_path))?;
    cfg.apply_cli(cli);
    let active_key = noise_profile::device_key(cfg.input.as_deref());
    match action {
        NoiseAction::Status { json } => {
            let store = noise_profile::NoiseProfileStore::load(&path)?;
            if json {
                let mut items = Vec::new();
                for (key, entry) in &store.devices {
                    items.push(format!(
                        "{{\"device\": \"{}\", \"active\": {}, \"learned_bands\": {}, \"noise_ema_dbfs\": {:.1}, \"updated_at\": {}, \"updated_secs_ago\": {}}}",
                        json_escape_text(key),
                        *key == active_key,
                        entry.bands.iter().filter(|&&v| v > 1e-12).count(),
                        entry.noise_ema_dbfs,
                        entry.updated_at,
                        now.saturating_sub(entry.updated_at)
                    ));
                }
                println!(
                    "{{\n  \"file\": \"{}\",\n  \"active_device\": \"{}\",\n  \"devices\": [{}]\n}}",
                    json_escape_text(&path.display().to_string()),
                    json_escape_text(&active_key),
                    items.join(", ")
                );
            } else {
                println!("Saved noise profiles: {}", path.display());
                println!("Active device key  : {}", active_key);
                if store.devices.is_empty() {
                    println!("  (none saved yet; the processor learns a floor while it runs)");
                } else {
                    for (key, entry) in &store.devices {
                        println!(
                            "  - {} {}({} learned bands, noise ema {:.1} dBFS, updated {})",
                            key,
                            if *key == active_key { "[active] " } else { "" },
                            entry.bands.iter().filter(|&&v| v > 1e-12).count(),
                            entry.noise_ema_dbfs,
                            features::format_age(now, entry.updated_at)
                        );
                    }
                }
                println!("Reset with `microphone-utilities noise reset` (or `--all`).");
            }
        }
        NoiseAction::Reset { all, json } => {
            let mut store = noise_profile::NoiseProfileStore::load(&path)?;
            let targets: Vec<String> = if all {
                store.devices.keys().cloned().collect()
            } else if store.devices.contains_key(&active_key) {
                vec![active_key.clone()]
            } else {
                Vec::new()
            };
            let backup = if targets.is_empty() { None } else { config::backup_file(&path)? };
            for key in &targets {
                store.devices.remove(key);
            }
            let remaining = store.devices.len();
            if !targets.is_empty() {
                store.save(&path)?;
            }
            if json {
                let list = targets.iter().map(|k| format!("\"{}\"", json_escape_text(k))).collect::<Vec<_>>().join(", ");
                println!(
                    "{{\"file\": \"{}\", \"removed\": [{}], \"remaining\": {}, \"backup\": {}}}",
                    json_escape_text(&path.display().to_string()),
                    list,
                    remaining,
                    match backup { Some(ref b) => format!("\"{}\"", json_escape_text(&b.display().to_string())), None => "null".to_string() }
                );
            } else if targets.is_empty() {
                println!("No saved noise profile to remove for device key '{}'.", active_key);
            } else {
                println!("Removed saved noise profile(s) for: {}", targets.join(", "));
                println!("Remaining saved devices: {}", remaining);
                if let Some(b) = backup {
                    println!("Previous noise profiles backed up to {}", b.display());
                }
                println!("If the processor is running, run `microphone-utilities send noise-reset` to clear its live floor.");
            }
        }
    }
    Ok(())
}

/// Parsed header of a MUML1 neural model (used by `models info|test`).
#[derive(Debug, Clone, PartialEq)]
struct MumlHeader {
    layers: u32,
    input: u32,
    hidden: u32,
    output: u32,
    act_hidden: u8,
    act_out: u8,
    scale_hidden: f32,
    scale_out: f32,
}

fn parse_muml_header(bytes: &[u8]) -> Result<MumlHeader> {
    if bytes.len() < 38 || &bytes[..8] != b"MUML1\0\0\0" {
        anyhow::bail!("not a MUML model (bad magic or truncated)");
    }
    let u32_at = |i: usize| -> u32 { u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) };
    let f32_at = |i: usize| -> f32 { f32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) };
    let header = MumlHeader {
        layers: u32_at(8),
        input: u32_at(12),
        hidden: u32_at(16),
        output: u32_at(20),
        act_hidden: bytes[24],
        act_out: bytes[25],
        scale_hidden: f32_at(26),
        scale_out: f32_at(30),
    };
    if header.layers == 0
        || header.layers > 8
        || header.input == 0
        || header.hidden == 0
        || header.output == 0
        || header.input > 512
        || header.hidden > 512
        || header.output > 512
    {
        anyhow::bail!("unsupported model dimensions");
    }
    let stored = u32_at(bytes.len() - 4);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&bytes[..bytes.len() - 4]);
    if hasher.finalize() != stored {
        anyhow::bail!("model checksum mismatch");
    }
    Ok(header)
}

fn activation_name(code: u8) -> &'static str {
    match code {
        1 => "relu",
        2 => "sigmoid",
        3 => "tanh",
        0 => "linear",
        _ => "unknown",
    }
}

/// Deterministic pseudo-random source for the synthetic model-test signals.
struct SynthRng(u32);
impl SynthRng {
    fn next_unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 as f64 / u32::MAX as f64) * 2.0 - 1.0
    }
}

/// Deterministic synthetic vowel "a", matching the formant/pitch model in
/// `scripts/generate_fixtures.py` (`speech("a", 101)`). No recordings.
fn synth_speech_a(seconds: f32, rate: u32) -> Vec<f32> {
    use std::f64::consts::PI;
    let n = (rate as f32 * seconds).max(0.0) as usize;
    let rate_f = rate.max(1) as f64;
    let formants = [(700.0f64, 0.9f64, 90.0f64), (1220.0, 0.7, 110.0), (2600.0, 0.35, 160.0)];
    let mut states = [[0.0f64; 2]; 3];
    let mut rng = SynthRng(101);
    let mut phase = 0.0f64;
    let mut samples = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / rate_f;
        let f0 = 110.0 + 18.0 * (2.0 * PI * 0.6 * t).sin() + 4.0 * (2.0 * PI * 5.1 * t).sin();
        phase += 2.0 * PI * f0 / rate_f;
        let frac = (phase / (2.0 * PI)) % 1.0;
        let glottal = if frac < 0.6 {
            (-(frac * 9.0) * (frac * 9.0)).exp() - 0.15
        } else {
            0.0
        };
        let syllable = (2.0 * PI * 1.7 * t + 0.3).sin().max(0.0).powf(0.6);
        let gate = if ((t * 3.1) as i64) % 4 != 3 { 1.0 } else { 0.05 };
        let voiced = glottal * syllable * gate;
        let mut s = 0.035 * voiced;
        for (k, (fc, gain, bw)) in formants.iter().enumerate() {
            let r = (-PI * bw / rate_f).exp();
            let w = 2.0 * PI * fc / rate_f;
            let a1 = 2.0 * r * w.cos();
            let a2 = -r * r;
            let y = (1.0 - r) * voiced + a1 * states[k][0] + a2 * states[k][1];
            states[k][1] = states[k][0];
            states[k][0] = y;
            s += gain * 0.12 * y;
        }
        if gate > 0.5 && ((t * 7.0) as i64) % 3 == 0 {
            s += 0.015 * rng.next_unit();
        }
        samples.push(s as f32);
    }
    let peak = samples.iter().fold(0.0f32, |m, &v| m.max(v.abs())).max(1e-9);
    for v in &mut samples {
        *v = *v / peak * 0.55;
    }
    samples
}

/// Deterministic pink-ish room noise (one-pole smoothed white noise) scaled to
/// about -20 dBFS RMS, like `noise-room.wav` from the fixture generator.
fn synth_room_noise(seconds: f32, rate: u32) -> Vec<f32> {
    let n = (rate as f32 * seconds).max(0.0) as usize;
    let mut rng = SynthRng(401);
    let mut state = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let white = rng.next_unit() as f32;
        state += 0.25 * (white - state);
        out.push(state);
    }
    let rms = (out.iter().map(|v| v * v).sum::<f32>() / n.max(1) as f32).sqrt().max(1e-9);
    let scale = 0.1 / rms;
    for v in &mut out {
        *v *= scale;
    }
    out
}

/// Build the real model input features for a waveform using the same DSP
/// feature extraction as the live processor (not hand-made band powers).
fn dsp_model_frames(cfg: &Config, samples: &[f32], rate: u32) -> Vec<[f32; ml::ML_INPUTS]> {
    let mut cfg = cfg.clone();
    cfg.isolation = 0.0;
    cfg.auto_level = false;
    cfg.presence = false;
    cfg.adaptive_noise_floor = false;
    cfg.transient_suppression = false;
    cfg.true_peak_limiter = false;
    cfg.ml_enabled = true;
    cfg.neural_vad = true;
    cfg.ml_model = None;
    cfg.vad_model = None;
    let mut proc = dsp::Processor::new(cfg, VoiceProfile::default());
    let fft = proc.fft_len();
    let hop = proc.hop().max(1);
    let mut out = vec![0.0f32; hop];
    let mut frames = Vec::new();
    let mut k = 0usize;
    while k * hop + fft <= samples.len() {
        proc.process_frame(&samples[k * hop..k * hop + fft], rate, &mut out);
        frames.push(proc.ml_input);
        k += 1;
    }
    frames
}

#[derive(Debug, Clone)]
struct ModelProbe {
    source: String,
    header: MumlHeader,
    weight_outputs: Vec<f32>,
    voice_prob: Option<f32>,
    mask_mean: Option<f32>,
    noise_voice_prob: Option<f32>,
    noise_mask_mean: Option<f32>,
    vad: Option<f32>,
    noise_vad: Option<f32>,
    separated: bool,
}

fn mean_outputs(
    net: &mut ml::NeuralNet,
    frames: &[[f32; ml::ML_INPUTS]],
    expected_outputs: usize,
    source: &str,
) -> Result<Vec<f32>> {
    if frames.is_empty() {
        anyhow::bail!("no feature frames extracted for {}", source);
    }
    let mut sum = vec![0.0f32; expected_outputs];
    let mut outputs = vec![0.0f32; expected_outputs];
    for feat in frames {
        if !net.forward(feat, &mut outputs) {
            anyhow::bail!("model inference failed for {}", source);
        }
        for (acc, v) in sum.iter_mut().zip(outputs.iter()) {
            *acc += if v.is_finite() { *v } else { 0.0 };
        }
    }
    let n = frames.len() as f32;
    for v in &mut sum {
        *v /= n;
    }
    Ok(sum)
}

fn probe_model(
    path: Option<&std::path::Path>,
    builtin: &[u8],
    expected_outputs: usize,
    label: &str,
    speech_frames: &[[f32; ml::ML_INPUTS]],
    noise_frames: &[[f32; ml::ML_INPUTS]],
) -> Result<ModelProbe> {
    let (bytes, source) = match path {
        Some(p) => (
            std::fs::read(p).with_context(|| format!("failed to read model {}", p.display()))?,
            p.display().to_string(),
        ),
        None => (builtin.to_vec(), format!("built-in {label}")),
    };
    let header = parse_muml_header(&bytes)?;
    if header.input as usize != ml::ML_INPUTS {
        anyhow::bail!("model expects {} inputs but this build provides {}", header.input, ml::ML_INPUTS);
    }
    if header.output as usize != expected_outputs {
        anyhow::bail!("model has {} outputs but the {label} runtime expects {}", header.output, expected_outputs);
    }
    let mut net = ml::NeuralNet::from_bytes(&bytes)
        .with_context(|| format!("failed to load {}", source))?;
    let speech = mean_outputs(&mut net, speech_frames, expected_outputs, &source)?;
    let noise = mean_outputs(&mut net, noise_frames, expected_outputs, &source)?;
    let mut probe = ModelProbe {
        source,
        header,
        weight_outputs: speech.clone(),
        voice_prob: None,
        mask_mean: None,
        noise_voice_prob: None,
        noise_mask_mean: None,
        vad: None,
        noise_vad: None,
        separated: false,
    };
    if expected_outputs == ml::ML_MASK_BANDS + 1 {
        let mask_mean = |o: &[f32]| {
            o[..ml::ML_MASK_BANDS].iter().map(|v| v.clamp(0.0, 1.0)).sum::<f32>()
                / ml::ML_MASK_BANDS as f32
        };
        let speech_p = speech[ml::ML_MASK_BANDS].clamp(0.0, 1.0);
        let noise_p = noise[ml::ML_MASK_BANDS].clamp(0.0, 1.0);
        let speech_m = mask_mean(&speech);
        let noise_m = mask_mean(&noise);
        probe.voice_prob = Some(speech_p);
        probe.mask_mean = Some(speech_m);
        probe.noise_voice_prob = Some(noise_p);
        probe.noise_mask_mean = Some(noise_m);
        // The speaker model must recognize synthetic speech and reject room noise.
        probe.separated = speech_p > 0.55 && noise_p < 0.2 && speech_m > noise_m;
    } else if expected_outputs == 1 {
        let speech_v = speech[0].clamp(0.0, 1.0);
        let noise_v = noise[0].clamp(0.0, 1.0);
        probe.vad = Some(speech_v);
        probe.noise_vad = Some(noise_v);
        probe.separated = speech_v > 0.5 && noise_v < 0.2;
    }
    Ok(probe)
}

fn model_probe_json(p: &ModelProbe) -> String {
    let mut out = format!(
        "{{\"source\": \"{}\", \"layers\": {}, \"input\": {}, \"hidden\": {}, \"output\": {}, \"hidden_activation\": \"{}\", \"output_activation\": \"{}\", \"scale_hidden\": {:.6}, \"scale_out\": {:.6}, \"separated\": {}",
        json_escape_text(&p.source), p.header.layers, p.header.input, p.header.hidden, p.header.output,
        activation_name(p.header.act_hidden), activation_name(p.header.act_out), p.header.scale_hidden, p.header.scale_out,
        p.separated
    );
    if let Some(v) = p.voice_prob {
        out.push_str(&format!(", \"voice_prob\": {:.3}", v));
    }
    if let Some(v) = p.mask_mean {
        out.push_str(&format!(", \"mask_mean\": {:.3}", v));
    }
    if let Some(v) = p.noise_voice_prob {
        out.push_str(&format!(", \"noise_voice_prob\": {:.3}", v));
    }
    if let Some(v) = p.noise_mask_mean {
        out.push_str(&format!(", \"noise_mask_mean\": {:.3}", v));
    }
    if let Some(v) = p.vad {
        out.push_str(&format!(", \"vad\": {:.3}", v));
    }
    if let Some(v) = p.noise_vad {
        out.push_str(&format!(", \"noise_vad\": {:.3}", v));
    }
    out.push('}');
    out
}

fn print_model_probe(label: &str, p: &ModelProbe) {
    println!(
        "  {}: {} [{}->{}->{}, {}/{}, scale {:.5}/{:.5}, crc ok]",
        label, p.source, p.header.input, p.header.hidden, p.header.output,
        activation_name(p.header.act_hidden), activation_name(p.header.act_out),
        p.header.scale_hidden, p.header.scale_out
    );
    if let (Some(prob), Some(mask)) = (p.voice_prob, p.mask_mean) {
        println!(
            "    test speech: voice_prob={:.3} mask_mean={:.3}",
            prob, mask
        );
        if let (Some(np), Some(nm)) = (p.noise_voice_prob, p.noise_mask_mean) {
            println!(
                "    test noise : voice_prob={:.3} mask_mean={:.3}",
                np, nm
            );
        }
    }
    if let Some(vad) = p.vad {
        println!("    test speech: vad={:.3}", vad);
        if let Some(nv) = p.noise_vad {
            println!("    test noise : vad={:.3}", nv);
        }
    }
    println!(
        "    separation: {}",
        if p.separated { "PASS" } else { "FAIL" }
    );
}

/// `models info|test`: inspect model headers and test inference on real DSP features
/// extracted from deterministic synthetic speech and room noise.
fn run_models(profile_path: &std::path::Path, cli: &Cli, action: ModelAction) -> Result<()> {
    let mut cfg = Config::load(&config::settings_path(profile_path))?;
    cfg.apply_cli(cli);
    match action {
        ModelAction::Info { json } => {
            let speaker_runtime = ml::MlRuntime::speaker(cfg.ml_model.as_deref());
            let vad_runtime = ml::VadRuntime::new(cfg.vad_model.as_deref());
            let builtin_speaker = parse_muml_header(ml::BUILTIN_SPEAKER_MODEL)?;
            let builtin_vad = parse_muml_header(ml::BUILTIN_VAD_MODEL)?;
            if json {
                println!(
                    "{{\n  \"compiled\": {},\n  \"ml_enabled\": {},\n  \"ml_strength\": {:.2},\n  \"speaker_active\": {},\n  \"speaker_source\": \"{}\",\n  \"speaker_builtin\": {{\"layers\": {}, \"input\": {}, \"hidden\": {}, \"output\": {}, \"hidden_activation\": \"{}\", \"output_activation\": \"{}\"}},\n  \"neural_vad\": {},\n  \"vad_active\": {},\n  \"vad_source\": \"{}\",\n  \"vad_builtin\": {{\"layers\": {}, \"input\": {}, \"hidden\": {}, \"output\": {}, \"hidden_activation\": \"{}\", \"output_activation\": \"{}\"}}\n}}",
                    cfg!(feature = "ml"),
                    cfg.ml_enabled, cfg.ml_strength,
                    speaker_runtime.active(), json_escape_text(speaker_runtime.source()),
                    builtin_speaker.layers, builtin_speaker.input, builtin_speaker.hidden, builtin_speaker.output,
                    activation_name(builtin_speaker.act_hidden), activation_name(builtin_speaker.act_out),
                    cfg.neural_vad,
                    vad_runtime.active(), json_escape_text(vad_runtime.source()),
                    builtin_vad.layers, builtin_vad.input, builtin_vad.hidden, builtin_vad.output,
                    activation_name(builtin_vad.act_hidden), activation_name(builtin_vad.act_out),
                );
            } else {
                println!("Neural models (compiled 'ml' feature: {})", cfg!(feature = "ml"));
                println!("  Speaker isolation: enabled={} strength={:.2} runtime={} source={}", cfg.ml_enabled, cfg.ml_strength, if speaker_runtime.active() { "active" } else { "fallback" }, speaker_runtime.source());
                println!("    built-in model: [{}->{}->{}, {}/{}, scale {:.5}/{:.5}]", builtin_speaker.input, builtin_speaker.hidden, builtin_speaker.output, activation_name(builtin_speaker.act_hidden), activation_name(builtin_speaker.act_out), builtin_speaker.scale_hidden, builtin_speaker.scale_out);
                if !speaker_runtime.active() {
                    println!("    WARN: custom speaker model failed to load; the DSP path is used instead.");
                }
                println!("  Neural VAD       : enabled={} runtime={} source={}", cfg.neural_vad, if vad_runtime.active() { "active" } else { "fallback" }, vad_runtime.source());
                println!("    built-in model: [{}->{}->{}, {}/{}, scale {:.5}/{:.5}]", builtin_vad.input, builtin_vad.hidden, builtin_vad.output, activation_name(builtin_vad.act_hidden), activation_name(builtin_vad.act_out), builtin_vad.scale_hidden, builtin_vad.scale_out);
                if !vad_runtime.active() {
                    println!("    WARN: custom VAD model failed to load; the DSP VAD is used instead.");
                }
                println!("Run `microphone-utilities models test` to test inference on real DSP features from synthetic speech and room noise.");
            }
        }
        ModelAction::Test { model, vad_model, json } => {
            if !cfg!(feature = "ml") {
                anyhow::bail!("models test needs the 'ml' feature (default) for DSP feature extraction; this build has no neural runtime");
            }
            let speaker_path = model.as_deref();
            let vad_path = vad_model.as_deref();
            // Real DSP feature extraction on deterministic synthetic audio:
            // 1.5 s of a synthetic vowel (same model as scripts/generate_fixtures.py)
            // and 1.5 s of synthetic room noise, at the fixtures' 16 kHz rate.
            let rate = 16_000u32;
            let speech_sig = synth_speech_a(1.5, rate);
            let noise_sig = synth_room_noise(1.5, rate);
            let extractor_cfg = Config::default();
            let speech_frames = dsp_model_frames(&extractor_cfg, &speech_sig, rate);
            let noise_frames = dsp_model_frames(&extractor_cfg, &noise_sig, rate);
            let speaker = probe_model(
                speaker_path,
                ml::BUILTIN_SPEAKER_MODEL,
                ml::ML_MASK_BANDS + 1,
                "speaker",
                &speech_frames,
                &noise_frames,
            )?;
            let vad = probe_model(
                vad_path,
                ml::BUILTIN_VAD_MODEL,
                1,
                "vad",
                &speech_frames,
                &noise_frames,
            )?;
            let mut failures: Vec<String> = Vec::new();
            if !speaker.separated {
                failures.push(format!(
                    "speaker model did not separate synthetic speech from noise (speech voice_prob={:.3} mask_mean={:.3}, noise voice_prob={:.3} mask_mean={:.3})",
                    speaker.voice_prob.unwrap_or(0.0),
                    speaker.mask_mean.unwrap_or(0.0),
                    speaker.noise_voice_prob.unwrap_or(0.0),
                    speaker.noise_mask_mean.unwrap_or(0.0),
                ));
            }
            if !vad.separated {
                failures.push(format!(
                    "VAD model did not separate synthetic speech from noise (speech vad={:.3}, noise vad={:.3})",
                    vad.vad.unwrap_or(0.0),
                    vad.noise_vad.unwrap_or(0.0),
                ));
            }
            if json {
                let err = if failures.is_empty() {
                    String::new()
                } else {
                    failures.join("; ")
                };
                println!(
                    "{{\n  \"ok\": {},\n  \"frames_speech\": {},\n  \"frames_noise\": {},\n  \"speaker\": {},\n  \"vad\": {},\n  \"error\": \"{}\"\n}}",
                    failures.is_empty(),
                    speech_frames.len(),
                    noise_frames.len(),
                    model_probe_json(&speaker),
                    model_probe_json(&vad),
                    json_escape_text(&err)
                );
            } else {
                println!("Model test (real DSP features from 1.5 s synthetic speech and 1.5 s synthetic room noise at 16 kHz):");
                print_model_probe("Speaker", &speaker);
                print_model_probe("VAD", &vad);
            }
            if !failures.is_empty() {
                anyhow::bail!("model test failed: {}", failures.join("; "));
            }
            if !json {
                println!("Both models loaded, passed checksum validation, and separated synthetic speech from noise.");
            }
        }
    }
    Ok(())
}

fn profile_vector_diff(a: &VoiceProfile, b: &VoiceProfile) -> (f32, f32) {
    let n = a.me_mean.len().min(b.me_mean.len()).max(1);
    let mut abs_sum = 0.0f32;
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for i in 0..n {
        let x = a.me_mean.get(i).copied().unwrap_or(0.0);
        let y = b.me_mean.get(i).copied().unwrap_or(0.0);
        abs_sum += (x - y).abs();
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let cosine = if na > 0.0 && nb > 0.0 { dot / (na.sqrt() * nb.sqrt()) } else { 0.0 };
    (abs_sum / n as f32, cosine)
}

/// `profile compare A B`: compare two profiles (active or saved names/paths).
fn run_profile_compare(profile_path: &std::path::Path, a: &str, b: &str, json: bool) -> Result<()> {
    let (a_name, a_path) = profiles::resolve_profile_spec(profile_path, a)?;
    let (b_name, b_path) = profiles::resolve_profile_spec(profile_path, b)?;
    let pa = VoiceProfile::load(&a_path)
        .with_context(|| format!("failed to load profile {}", a_path.display()))?;
    let pb = VoiceProfile::load(&b_path)
        .with_context(|| format!("failed to load profile {}", b_path.display()))?;
    let (mean_abs_diff, cosine) = profile_vector_diff(&pa, &pb);
    let (a_lo, a_hi) = pa.pitch_range();
    let (b_lo, b_hi) = pb.pitch_range();
    if json {
        println!(
            "{{\n  \"a\": {{\"name\": \"{}\", \"path\": \"{}\", \"schema\": {}, \"trained\": {}, \"me_frames\": {}, \"not_me_frames\": {}, \"pitch_min\": {:.1}, \"pitch_max\": {:.1}}},\n  \"b\": {{\"name\": \"{}\", \"path\": \"{}\", \"schema\": {}, \"trained\": {}, \"me_frames\": {}, \"not_me_frames\": {}, \"pitch_min\": {:.1}, \"pitch_max\": {:.1}}},\n  \"mean_abs_diff\": {:.4},\n  \"cosine_similarity\": {:.4},\n  \"same_file\": {}\n}}",
            json_escape_text(&a_name), json_escape_text(&a_path.display().to_string()), pa.version, pa.is_trained(), pa.me_count, pa.not_me_count, a_lo, a_hi,
            json_escape_text(&b_name), json_escape_text(&b_path.display().to_string()), pb.version, pb.is_trained(), pb.me_count, pb.not_me_count, b_lo, b_hi,
            mean_abs_diff, cosine,
            std::fs::canonicalize(&a_path).ok() == std::fs::canonicalize(&b_path).ok() && a_path.exists()
        );
    } else {
        println!("Profile comparison");
        println!("  A: {} ({}) schema v{}, {}, {} me / {} not-me frames, pitch {:.0}-{:.0} Hz", a_name, a_path.display(), pa.version, if pa.is_trained() { "trained" } else { "untrained" }, pa.me_count, pa.not_me_count, a_lo, a_hi);
        println!("  B: {} ({}) schema v{}, {}, {} me / {} not-me frames, pitch {:.0}-{:.0} Hz", b_name, b_path.display(), pb.version, if pb.is_trained() { "trained" } else { "untrained" }, pb.me_count, pb.not_me_count, b_lo, b_hi);
        println!("  Mean |difference| of me vectors : {:.4} (lower = more similar)", mean_abs_diff);
        println!("  Cosine similarity of me vectors : {:.4} (1.0 = identical direction)", cosine);
        println!("  Pitch ranges overlap            : {}", !(a_hi < b_lo || b_hi < a_lo));
        println!("  Frames differ (me / not-me)     : {} / {}", pa.me_count.max(pb.me_count) - pa.me_count.min(pb.me_count), pa.not_me_count.max(pb.not_me_count) - pa.not_me_count.min(pb.not_me_count));
    }
    Ok(())
}

/// JSON snapshot for `features recommend --json` (optional preview threshold).
fn recommendation_json(state: &FeatureState, now: u64, days_override: Option<u32>) -> String {
    let recs = state.recommendations_with(now, days_override);
    let mut items = Vec::new();
    for r in &recs {
        items.push(format!(
            "{{\"id\": \"{}\", \"name\": \"{}\", \"days_unused\": {}, \"last_used\": {}}}",
            json_escape_text(&r.id), json_escape_text(&r.name), r.days_unused, r.last_used
        ));
    }
    format!(
        "{{\n  \"enabled\": {},\n  \"inactive_days\": {},\n  \"preview_days\": {},\n  \"count\": {},\n  \"recommendations\": [{}]\n}}",
        state.recommendations.enabled,
        state.recommendations.inactive_days,
        match days_override { Some(d) => d.clamp(1, 3650).to_string(), None => "null".to_string() },
        recs.len(),
        items.join(", ")
    )
}

fn doctor_push(checks: &mut Vec<(&'static str, &'static str, String)>, name: &'static str, level: &'static str, detail: String) {
    checks.push((name, level, detail));
}

/// `doctor`: quick PASS/WARN/FAIL health report for installs, profiles, audio,
/// models, IPC, and updates. Exit code 1 when any check fails.
fn run_doctor(profile_path: &std::path::Path, json: bool) -> Result<()> {
    use profile::PROFILE_VERSION;
    let mut checks: Vec<(&'static str, &'static str, String)> = Vec::new();
    // 1. Version and compiled capabilities.
    let mut caps: Vec<&str> = Vec::new();
    if cfg!(feature = "tray") { caps.push("tray"); }
    if cfg!(feature = "ml") { caps.push("ml"); }
    if cfg!(all(feature = "gui", windows)) { caps.push("gui"); }
    doctor_push(&mut checks, "version", "PASS", format!("Microphone Utilities v{} ({})", env!("CARGO_PKG_VERSION"), if caps.is_empty() { "core".to_string() } else { caps.join(", ") }));
    // 2. Voice profile.
    if !profile_path.exists() {
        doctor_push(&mut checks, "profile", "WARN", format!("no profile at {} yet; run `enroll`", profile_path.display()));
    } else {
        match VoiceProfile::load(profile_path) {
            Ok(p) => {
                let (lo, hi) = p.pitch_range();
                let state = if p.is_trained() { "trained" } else if p.match_ready() { "partially trained" } else { "untrained" };
                doctor_push(&mut checks, "profile", if p.is_trained() { "PASS" } else { "WARN" }, format!("schema v{} (current v{}), checksum ok, {}, {} me / {} not-me frames, pitch {:.0}-{:.0} Hz", p.version, PROFILE_VERSION, state, p.me_count, p.not_me_count, lo, hi));
            }
            Err(e) => doctor_push(&mut checks, "profile", "FAIL", format!("cannot load {}: {:#}", profile_path.display(), e)),
        }
    }
    // 3. Settings file.
    let settings_path = config::settings_path(profile_path);
    let mut loaded_cfg = None;
    match std::fs::read_to_string(&settings_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            doctor_push(&mut checks, "settings", "PASS", "no settings.toml yet; built-in defaults are valid".to_string());
        }
        Err(e) => doctor_push(&mut checks, "settings", "FAIL", format!("cannot read {}: {}", settings_path.display(), e)),
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(raw) => {
                let mut clean = raw.clone();
                clean.sanitize();
                let raw_t = toml::to_string(&raw).ok().and_then(|s| s.parse::<toml::Table>().ok()).unwrap_or_default();
                let clean_t = toml::to_string(&clean).ok().and_then(|s| s.parse::<toml::Table>().ok()).unwrap_or_default();
                let changed: Vec<String> = raw_t.iter().filter(|(k, v)| clean_t.get(*k) != Some(*v)).map(|(k, _)| k.clone()).collect();
                if changed.is_empty() {
                    doctor_push(&mut checks, "settings", "PASS", "settings.toml parsed; all values in range".to_string());
                } else {
                    doctor_push(&mut checks, "settings", "WARN", format!("settings.toml parsed; {} value(s) clamped/normalized: {}", changed.len(), changed.join(", ")));
                }
                loaded_cfg = Some(clean);
            }
            Err(e) => doctor_push(&mut checks, "settings", "FAIL", format!("cannot parse {}: {}", settings_path.display(), e)),
        },
    }
    let cfg = loaded_cfg.unwrap_or_default();
    // 4. Feature state.
    let now = features::now_unix();
    match FeatureState::load_or_default(&profile_path, now) {
        Ok(state) => doctor_push(&mut checks, "features", "PASS", format!("{} of {} features installed, recommendations {}", state.installed.len(), features::available_ids().len(), if state.recommendations.enabled { "on" } else { "off" })),
        Err(e) => doctor_push(&mut checks, "features", "FAIL", format!("cannot load feature state: {:#}", e)),
    }
    // 5. Learned noise profiles.
    let np = config::noise_profiles_path(profile_path);
    match noise_profile::NoiseProfileStore::load(&np) {
        Ok(store) => doctor_push(&mut checks, "noise-profiles", "PASS", if store.devices.is_empty() { "no saved per-device noise floors yet (learned on first run)".to_string() } else { format!("{} saved device noise floor(s)", store.devices.len()) }),
        Err(e) => doctor_push(&mut checks, "noise-profiles", "FAIL", format!("cannot load {}: {:#}", np.display(), e)),
    }
    // 6. Neural models.
    if cfg!(feature = "ml") {
        let speaker = ml::MlRuntime::speaker(cfg.ml_model.as_deref());
        let vad = ml::VadRuntime::new(cfg.vad_model.as_deref());
        let (sl, vl) = (if speaker.active() { "active" } else { "inactive" }, if vad.active() { "active" } else { "inactive" });
        let ok = speaker.active() && vad.active();
        doctor_push(&mut checks, "models", if ok { "PASS" } else { "WARN" }, format!("speaker model: {}, VAD model: {}", sl, vl));
    } else {
        doctor_push(&mut checks, "models", "WARN", "compiled without the 'ml' feature; DSP isolation only".to_string());
    }
    // 7. Default audio input.
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    match host.default_input_device() {
        Some(dev) => doctor_push(&mut checks, "audio", "PASS", format!("default input: {}", dev.name().unwrap_or_else(|_| "(unnamed)".to_string()))),
        None => doctor_push(&mut checks, "audio", "WARN", "no default input device found (no microphone, headless machine, or audio service off)".to_string()),
    }
    // 8. Live IPC token.
    let token_path = config::ipc_token_path(profile_path);
    if token_path.exists() {
        doctor_push(&mut checks, "ipc", "PASS", format!("live token present at {} (processor/IPC was started)", token_path.display()));
    } else {
        doctor_push(&mut checks, "ipc", "WARN", "no ipc.token; the processor is not running or IPC is disabled".to_string());
    }
    // 9. Install kind.
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let marker = exe_dir.as_ref().map(|d| d.join(".mu-install"));
    match marker.as_deref().map(std::fs::read_to_string) {
        Some(Ok(kind)) if !kind.trim().is_empty() => {
            let kind = classify_install_marker(&kind);
            doctor_push(&mut checks, "install", "PASS", format!("installed copy ({})", kind));
        }
        _ => doctor_push(&mut checks, "install", "WARN", "portable/development copy (no .mu-install marker beside the executable)".to_string()),
    }
    // 10. Updates.
    match update::staged_update(&profile_path) {
        Some(s) => doctor_push(&mut checks, "update", "WARN", format!("update v{} is staged and will install per update_mode '{}'", s.version, cfg.update_mode)),
        None => doctor_push(&mut checks, "update", "PASS", format!("no staged update (current v{}, auto-update {})", env!("CARGO_PKG_VERSION"), if cfg.auto_update { "on" } else { "off" })),
    }
    // 11. Debug capture folder.
    let dbg = config::debug_capture_dir(profile_path);
    let dbg_summary = diagnostics::debug_snippet_summary(&dbg);
    doctor_push(&mut checks, "debug-capture", "PASS", if dbg_summary.count > 0 {
        format!("{} snippet(s), {} byte(s) in {}", dbg_summary.count, dbg_summary.bytes, dbg.display())
    } else {
        "off (no debug snippets saved)".to_string()
    });
    // 12. Daemon log (written by GUI/tray/autostart background starts).
    let daemon_log = profile_path.with_file_name("daemon.log");
    match std::fs::read_to_string(&daemon_log) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            doctor_push(&mut checks, "daemon-log", "PASS", "no daemon.log yet (the processor has not been started in the background)".to_string());
        }
        Err(e) => doctor_push(&mut checks, "daemon-log", "WARN", format!("cannot read {}: {}", daemon_log.display(), e)),
        Ok(text) => {
            let error_line = text
                .lines()
                .rev()
                .find(|l| {
                    let lower = l.to_ascii_lowercase();
                    lower.contains("error") || lower.contains("failed") || lower.contains("unavailable") || lower.contains("panicked")
                })
                .map(|l| l.trim().to_string());
            match error_line {
                Some(line) => doctor_push(&mut checks, "daemon-log", "WARN", format!("{} contains a recent problem line: {}", daemon_log.display(), line.chars().take(140).collect::<String>())),
                None => doctor_push(&mut checks, "daemon-log", "PASS", format!("{} present ({} byte(s)), no error lines found", daemon_log.display(), text.len())),
            }
        }
    }
    // 13. Profile directory writable.
    let data_dir = profile_path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::path::PathBuf::from("."));
    if !data_dir.exists() {
        doctor_push(&mut checks, "profile-dir", "WARN", format!("data directory {} does not exist yet", data_dir.display()));
    } else {
        let probe = data_dir.join(format!(".mu-write-test-{}", std::process::id()));
        match std::fs::write(&probe, b"ok").and_then(|_| std::fs::remove_file(&probe)) {
            Ok(()) => doctor_push(&mut checks, "profile-dir", "PASS", format!("{} is writable", data_dir.display())),
            Err(e) => doctor_push(&mut checks, "profile-dir", "FAIL", format!("{} is not writable: {}", data_dir.display(), e)),
        }
    }
    // 14. DSP latency geometry.
    let lookahead_ms = cfg.fft_len.saturating_sub(cfg.hop) as f32 / 48.0;
    doctor_push(&mut checks, "latency", "PASS", format!("fft={} hop={} ({}x overlap), algorithmic lookahead {:.1} ms at 48 kHz", cfg.fft_len, cfg.hop, if cfg.hop == 0 { 0 } else { cfg.fft_len / cfg.hop }, lookahead_ms));
    // 15. Auto-start entry.
    match autostart::current_mode() {
        Some(autostart::StartupMode::Core) => doctor_push(&mut checks, "autostart", "PASS", "logon auto-start is installed (background processor only)".to_string()),
        Some(autostart::StartupMode::Tray) => doctor_push(&mut checks, "autostart", "PASS", "logon auto-start is installed (background processor + tray)".to_string()),
        None => doctor_push(&mut checks, "autostart", "PASS", "logon auto-start is off".to_string()),
    }
    // 16. Live IPC liveness probe (only when a token exists).
    if token_path.exists() {
        match ipc::request_command(&["ping".to_string()], &token_path, None) {
            Ok(reply) if reply.starts_with("pong") => doctor_push(&mut checks, "ipc-live", "PASS", format!("running processor answered: {}", reply)),
            Ok(reply) => doctor_push(&mut checks, "ipc-live", "WARN", format!("token present but the processor answered unexpectedly: {}", reply)),
            Err(e) => doctor_push(&mut checks, "ipc-live", "WARN", format!("token present but the running processor did not answer ping: {:#}", e)),
        }
    }
    let _ = now;
    let passed = checks.iter().filter(|c| c.1 == "PASS").count();
    let warned = checks.iter().filter(|c| c.1 == "WARN").count();
    let failed = checks.iter().filter(|c| c.1 == "FAIL").count();
    if json {
        println!("{{\n  \"version\": \"{}\",\n  \"passed\": {},\n  \"warnings\": {},\n  \"failed\": {},\n  \"checks\": [", env!("CARGO_PKG_VERSION"), passed, warned, failed);
        for (idx, (name, level, detail)) in checks.iter().enumerate() {
            let comma = if idx + 1 == checks.len() { "" } else { "," };
            println!("    {{\"name\": \"{}\", \"level\": \"{}\", \"detail\": \"{}\"}}{}", name, level, json_escape_text(detail), comma);
        }
        println!("  ]\n}}");
    } else {
        println!("Microphone Utilities doctor (v{})", env!("CARGO_PKG_VERSION"));
        for (name, level, detail) in &checks {
            println!("[{}] {}: {}", level, name, detail);
        }
        println!("doctor: {} passed, {} warning(s), {} failed", passed, warned, failed);
    }
    if failed > 0 {
        std::process::exit(1);
    }
    Ok(())
}

fn print_recommendation_list(state: &FeatureState, now: u64, days_override: Option<u32>) {
    if let Some(days) = days_override {
        let recs = state.recommendations_with(now, Some(days));
        if recs.is_empty() {
            println!(
                "No uninstall recommendations after {} unused days.",
                days.clamp(1, 3650)
            );
        } else {
            println!("Preview: unused after {} days:", days.clamp(1, 3650));
            for r in recs {
                println!(
                    "  - {} ({}) has not been used for {} days",
                    r.name, r.id, r.days_unused
                );
            }
        }
        if !state.recommendations.enabled {
            println!("Note: uninstall recommendations are currently turned off; preview only.");
        }
        return;
    }
    if !state.recommendations.enabled {
        println!(
            "Uninstall recommendations are turned off. Turn on with `microphone-utilities features recommend --on`."
        );
        return;
    }
    let recs = state.recommendations(now);
    if recs.is_empty() {
        println!(
            "No features are currently recommended for uninstall (threshold: {} unused days).",
            state.recommendations.inactive_days
        );
    } else {
        println!(
            "Unused-feature uninstall recommendations (threshold: {} days):",
            state.recommendations.inactive_days
        );
        for r in recs {
            println!(
                "  - {} ({}) has not been used for {} days",
                r.name, r.id, r.days_unused
            );
        }
        println!(
            "Uninstall with `microphone-utilities features uninstall <FEATURE>` or manage in the Feature Manager UI."
        );
    }
}

/// Serve the Feature Manager UI until Ctrl+C. The random per-session token in
/// the URL protects the localhost server from other local processes/pages.
fn run_feature_ui(profile_path: PathBuf, mode: &'static str, no_open: bool) -> Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_handler = stop.clone();
    ctrlc::set_handler(move || stop_handler.store(true, Ordering::SeqCst))
        .context("failed to install Ctrl+C handler")?;
    let server = feature_ui::FeatureUiServer::start(profile_path.clone(), mode)?;
    println!("Feature Manager: {}", server.url());
    if no_open {
        println!("Open the URL above in your browser, then press Ctrl+C here to stop the server.");
    } else if server.open_browser() {
        println!("Opened the Feature Manager in your browser. Press Ctrl+C here to stop the server.");
    } else {
        println!("Could not launch a browser automatically; open the URL above. Press Ctrl+C to stop.");
    }
    let settings_path = config::settings_path(&profile_path);
    let mut update_feature = FeatureState::load_or_default(&profile_path, features::now_unix())
        .map(|s| s.is_installed("auto-update"))
        .unwrap_or(false);
    let mut poll = 0u32;
    while !stop.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(100));
        poll += 1;
        // The standalone manager has no control loop; refresh feature state
        // while it is open and honor immediate timing as soon as a newer update
        // is staged.
        if poll % 10 == 0 {
            update_feature = FeatureState::load_or_default(&profile_path, features::now_unix())
                .map(|s| s.is_installed("auto-update"))
                .unwrap_or(false);
            if update_feature && update::has_newer_staged_update(&profile_path) {
                let cfg = Config::load(&settings_path).unwrap_or_default();
                if update::UpdateMode::from_config(&cfg) == update::UpdateMode::Immediate {
                    match update::apply_pending_after_exit(&profile_path, true) {
                        Ok(true) => {
                            println!("Installing update v{} and restarting Microphone Utilities...", update::staged_update(&profile_path).map(|s| s.version).unwrap_or_default());
                            break;
                        }
                        Ok(false) => {}
                        Err(e) => eprintln!("Could not schedule update install: {:#}", e),
                    }
                }
            }
        }
    }
    // On exit, honor background/on-exit timing (next-launch stays staged;
    // immediate was handled above).
    if update_feature && update::has_newer_staged_update(&profile_path) {
        let cfg = Config::load(&settings_path).unwrap_or_default();
        let restart = match update::UpdateMode::from_config(&cfg) {
            update::UpdateMode::Immediate | update::UpdateMode::Background => Some(true),
            update::UpdateMode::OnExit => Some(false),
            update::UpdateMode::NextLaunch => None,
        };
        if let Some(restart) = restart {
            match update::apply_pending_after_exit(&profile_path, restart) {
                Ok(true) => println!(
                    "Staged update will be installed after this window closes{}",
                    if restart { " and Microphone Utilities restarted" } else { "" }
                ),
                Ok(false) => {}
                Err(e) => eprintln!("Could not schedule staged update: {:#}", e),
            }
        }
    }
    Ok(())
}

/// Resolve config and feature state, then run the live processor. Shared by the
/// CLI, the Windows service body, and the native app's headless engine path.
pub(crate) fn run_processor(cli: Cli, profile_path: PathBuf) -> Result<()> {
    let (_, settings_path, mut cfg) = resolve_config(&cli)?;
    let now = features::now_unix();
    let feature_state = FeatureState::load_or_init(&profile_path, now)?;
    features::apply_gates(&mut cfg, &feature_state);
    run_processor_with(cli, profile_path, settings_path, cfg, feature_state)
}

fn run_processor_with(
    cli: Cli,
    profile_path: PathBuf,
    settings_path: PathBuf,
    mut cfg: Config,
    feature_state: FeatureState,
) -> Result<()> {
    // Reject a second live instance before it opens audio devices or touches
    // the shared IPC port/token file.
    let _instance = instance::acquire(instance::INSTANCE_MUTEX_NAME)?.ok_or_else(|| {
        anyhow::anyhow!(
            "Microphone Utilities is already running; use `microphone-utilities send status` to control it"
        )
    })?;
    // A stop-request file left by an earlier run (for example Stop pressed
    // while nothing was running) must not stop this new processor. The guard
    // clears stale requests now and removes the file on exit.
    let _stop_request = instance::StopRequestGuard::arm(&profile_path);
    if cli.log_file.is_some() {
        eprintln!("[Microphone Utilities] --log-file only applies with --daemon; foreground logs go to stderr.");
    }

    if feature_state.is_installed("autostart") {
        match autostart::heal_if_installed() {
            Ok(true) => {
                eprintln!("[Microphone Utilities] repaired auto-start hidden launcher/registry entry for the current executable.");
            }
            Ok(false) => {}
            Err(e) => eprintln!("[Microphone Utilities] auto-start self-heal skipped: {:#}", e),
        }
    }

    let changes = features::apply_gates(&mut cfg, &feature_state);
    if changes.any() {
        let mut gated = Vec::new();
        if changes.isolation {
            gated.push("voice-isolation");
        }
        if changes.auto_level {
            gated.push("auto-level");
        }
        if changes.presence {
            gated.push("stereo-presence");
        }
        if changes.ml {
            gated.push("neural-isolation");
        }
        if changes.neural_vad {
            gated.push("neural-vad");
        }
        if changes.aec {
            gated.push("echo-cancellation");
        }
        if changes.loopback {
            gated.push("loopback-reference");
        }
        eprintln!(
            "[Microphone Utilities] ignoring settings for uninstalled feature(s): {}",
            gated.join(", ")
        );
    }

    let profile = VoiceProfile::load_or_default(&profile_path)?;
    if !profile.is_trained() {
        eprintln!(
            "[Microphone Utilities] No voice profile found yet. Run `microphone-utilities enroll` first for best isolation. \
             Continuing with generic voice detection."
        );
    } else {
        eprintln!("[Microphone Utilities] Loaded voice profile: {}", profile_path.display());
    }

    // Surface unused-feature uninstall recommendations on startup; the Feature
    // Manager UI provides the cancel/gear controls next to each recommendation.
    let startup_recs = feature_state.recommendations(features::now_unix());
    if !startup_recs.is_empty() {
        let summary: Vec<String> = startup_recs
            .iter()
            .map(|r| format!("{} (unused {}d)", r.name, r.days_unused))
            .collect();
        eprintln!(
            "[Microphone Utilities] Uninstall recommendations: {}",
            summary.join(", ")
        );
        eprintln!(
            "  Review/uninstall with `microphone-utilities features manage`, or turn these off with `features recommend --off`."
        );
    }

    let state = SharedState::new(profile_path.clone());
    let (tx, rx): (Sender<ControlMsg>, Receiver<ControlMsg>) = bounded(256);

    // Ctrl+C -> quit
    {
        let tx = tx.clone();
        let state = state.clone();
        ctrlc::set_handler(move || {
            state.running.store(false, Ordering::SeqCst);
            let _ = tx.send(ControlMsg::Quit);
        })
        .context("failed to install Ctrl+C handler")?;
    }

    let processor = Arc::new(parking_lot::Mutex::new(Processor::new(cfg.clone(), profile)));

    // Optional WASAPI loopback reference capture (Windows only; no-op elsewhere).
    let want_loopback = cfg.aec_enabled || cfg.loopback_reference;
    if want_loopback && !state.loopback_started.swap(true, Ordering::SeqCst) {
        if loopback::spawn_loopback(
            state.far_end.clone(),
            state.far_history.clone(),
            state.input_rate.clone(),
            state.loopback_stop.clone(),
        )
        .is_none()
        {
            state.loopback_started.store(false, Ordering::SeqCst);
        }
    }

    // Optional privacy-bounded debug capture (opt-in via --record-debug).
    let mut debug_stop: Option<Arc<AtomicBool>> = None;
    let mut debug_handle: Option<thread::JoinHandle<()>> = None;
    if cli.record_debug {
        features::require_installed(&profile_path, "debug-capture")?;
        let dir = config::debug_capture_dir(&profile_path);
        let mut dcfg = diagnostics::DebugConfig::new(dir);
        if let Some(max) = cli.debug_max_files {
            dcfg.max_files = max;
        }
        if let Some(secs) = cli.debug_seconds {
            dcfg.snippet_seconds = secs;
        }
        let dcfg = dcfg.sanitized();
        eprintln!(
            "[Microphone Utilities] debug capture enabled: {} (max {} files, {:.1} s snippets)",
            dcfg.dir.display(),
            dcfg.max_files,
            dcfg.snippet_seconds
        );
        let recorder = diagnostics::DebugRecorder::new(dcfg);
        *state.debug.lock() = Some(recorder.clone());
        let stop = Arc::new(AtomicBool::new(false));
        match diagnostics::spawn_writer(recorder, processor.clone(), stop.clone()) {
            Ok(h) => {
                debug_stop = Some(stop);
                debug_handle = Some(h);
            }
            Err(e) => eprintln!("[Microphone Utilities] debug capture disabled: {:#}", e),
        }
    }

    // Spawn audio engine
    let audio_state = state.clone();
    let audio_processor = processor.clone();
    let audio_cli = cli.clone();
    let audio_profile = profile_path.clone();
    let audio_handle = thread::Builder::new()
        .name("mic-audio".into())
        .spawn(move || {
            if let Err(e) = audio::run_live(audio_cli.stats, audio_profile, audio_processor, audio_state.clone()) {
                eprintln!("[Microphone Utilities] audio error: {:#}", e);
                audio_state.running.store(false, Ordering::SeqCst);
            }
        })
        .context("failed to spawn audio thread")?;

    // Start local IPC control server (per-user pipe or localhost fallback) only
    // when the ipc-control feature is installed.
    let token_path = config::ipc_token_path(&profile_path);
    let ipc_handle = if feature_state.is_installed("ipc-control") {
        ipc::start_server(state.clone(), tx.clone(), processor.clone(), token_path.clone())?
    } else {
        eprintln!("[Microphone Utilities] Live IPC control skipped: the 'ipc-control' feature is not installed.");
        None
    };
    state.ipc_enabled.store(ipc_handle.is_some(), Ordering::SeqCst);

    let ipc_banner = if ipc_handle.is_some() {
        ipc::endpoint_name()
    } else {
        "disabled".to_string()
    };
    if !cli.quiet {
        eprintln!("[Microphone Utilities] Running. Press Ctrl+C to stop.");
        eprintln!("  mode={:?} gain_db={} auto_level={} isolation={} presence={} limiter={} dBFS true_peak_limiter={} transient_suppression={} fft={} hop={} adaptive_noise={} noise_strength={} noise_attack={} stats={} ipc={}",
            cli.mode, cfg.gain_db, cfg.auto_level, cfg.isolation, cfg.presence, cfg.limiter_dbfs, cfg.true_peak_limiter, cfg.transient_suppression, cfg.fft_len, cfg.hop, cfg.adaptive_noise_floor, cfg.adaptive_noise_strength, cfg.adaptive_noise_attack, cli.stats, ipc_banner);
    }
    if ipc_handle.is_some() {
        eprintln!("  IPC token: {} (read by `send` automatically, or pass --token <TOKEN>)", token_path.display());
    }

    let mut startup_used: Vec<&'static str> = Vec::new();
    if cli.autostarted {
        startup_used.push("autostart");
    }

    match cli.mode {
        RunMode::Background => {
            run_control_loop(
                rx,
                processor.clone(),
                state.clone(),
                profile_path.clone(),
                settings_path.clone(),
                startup_used,
            )?;
        }
        RunMode::Tray => {
            #[cfg(feature = "tray")]
            {
                if feature_state.is_installed("tray-ui") {
                    startup_used.push("tray-ui");
                    // Control loop runs on a dedicated thread while the tray event loop owns the main thread.
                    let loop_state = state.clone();
                    let loop_processor = processor.clone();
                    let loop_profile = profile_path.clone();
                    let loop_settings = settings_path.clone();
                    let loop_handle = thread::Builder::new()
                        .name("mu-control".into())
                        .spawn(move || {
                            let _ = run_control_loop(
                                rx,
                                loop_processor,
                                loop_state,
                                loop_profile,
                                loop_settings,
                                startup_used,
                            );
                        })
                        .context("failed to spawn control loop thread")?;
                    let tray_result = tray::run_tray(
                        state.clone(),
                        tx.clone(),
                        processor.clone(),
                        settings_path.clone(),
                        profile_path.clone(),
                    );
                    state.running.store(false, Ordering::SeqCst);
                    // Let the control loop finish any in-flight save before closing.
                    let _ = loop_handle.join();
                    tray_result?;
                } else {
                    eprintln!("[Microphone Utilities] System tray feature 'tray-ui' is not installed. Running in background mode.");
                    run_control_loop(
                        rx,
                        processor.clone(),
                        state.clone(),
                        profile_path.clone(),
                        settings_path.clone(),
                        startup_used,
                    )?;
                }
            }
            #[cfg(not(feature = "tray"))]
            {
                eprintln!("[Microphone Utilities] Tray mode requested but binary was built without --features tray. Running in background mode.");
                run_control_loop(
                    rx,
                    processor.clone(),
                    state.clone(),
                    profile_path.clone(),
                    settings_path.clone(),
                    startup_used,
                )?;
            }
        }
    }

    state.running.store(false, Ordering::SeqCst);
    state.loopback_stop.store(true, Ordering::SeqCst);
    *state.debug.lock() = None;
    if let Some(stop) = debug_stop {
        stop.store(true, Ordering::SeqCst);
    }
    if let Some(handle) = debug_handle {
        let _ = handle.join();
    }
    // Join the IPC thread so it removes the per-run token file deterministically.
    if let Some(handle) = ipc_handle {
        if handle.join().is_err() {
            let _ = std::fs::remove_file(&token_path);
        }
    }
    let _ = audio_handle.join();
    // Live control changes were already persisted to settings.toml as they
    // happened; only the (possibly refined) profile and learned noise profile
    // need saving on exit.
    let noise_snapshot = {
        let p = processor.lock();
        if let Err(e) = p.profile.save(&profile_path) {
            eprintln!("[Microphone Utilities] failed to save profile on exit: {:#}", e);
        }
        let (bands, ema) = p.export_noise_state();
        let learned = p.noise_snapshot().learned_bands;
        (
            noise_profile::device_key(p.config.input.as_deref()),
            learned,
            bands,
            ema,
        )
    };
    if noise_snapshot.1 > 0 {
        if let Err(e) = noise_profile::save_device_entry(
            &profile_path,
            &noise_snapshot.0,
            &noise_snapshot.2,
            noise_snapshot.3,
            features::now_unix(),
        ) {
            eprintln!(
                "[Microphone Utilities] failed to save adaptive noise profile on exit: {:#}",
                e
            );
        }
    }

    // Install a staged update now when the selected timing asks for it at exit.
    // A --update-mode override wins; otherwise use the latest live config so
    // settings hot-reloads (CLI mode change, Settings UI) are honored.
    let exit_update_mode = if cli.update_mode.is_some() {
        cfg.update_mode.clone()
    } else {
        processor.lock().config.update_mode.clone()
    };
    apply_update_on_exit(
        &profile_path,
        &settings_path,
        feature_state.is_installed("auto-update"),
        Some(exit_update_mode.as_str()),
    );

    eprintln!("[Microphone Utilities] Stopped.");
    Ok(())
}

/// Ask a running processor to stop and wait for its instance mutex before an
/// update replaces the executable. Returns the guard so the caller keeps the
/// mutex until the swap helper is scheduled.
fn stop_processor_for_update(profile_path: &std::path::Path) -> Result<Option<instance::InstanceGuard>> {
    if !instance::exists(instance::INSTANCE_MUTEX_NAME) {
        return Ok(None);
    }
    if let Err(e) = ipc::stop_processor(profile_path, std::time::Duration::from_secs(12)) {
        anyhow::bail!(
            "Microphone Utilities is still running and did not stop ({:#}); close it (or stop the processor) and run the update again",
            e
        );
    }
    for _ in 0..30 {
        if let Ok(Some(guard)) = instance::acquire(instance::INSTANCE_MUTEX_NAME) {
            return Ok(Some(guard));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    anyhow::bail!(
        "Microphone Utilities is still running and did not stop; close it (or stop the processor) and run the update again"
    )
}

/// Apply a staged update when the app exits, according to `update_mode`.
fn apply_update_on_exit(
    profile_path: &std::path::Path,
    settings_path: &std::path::Path,
    update_feature: bool,
    mode_override: Option<&str>,
) {
    if !update_feature || !update::has_newer_staged_update(profile_path) {
        return;
    }
    let mode = mode_override
        .and_then(update::UpdateMode::parse)
        .unwrap_or_else(|| {
            let cfg = Config::load(settings_path).unwrap_or_default();
            update::UpdateMode::from_config(&cfg)
        });
    let restart = match mode {
        update::UpdateMode::NextLaunch => return,
        update::UpdateMode::Immediate | update::UpdateMode::Background => true,
        update::UpdateMode::OnExit => false,
    };
    match update::apply_pending_after_exit(profile_path, restart) {
        Ok(true) => eprintln!(
            "[Microphone Utilities] staged update will be installed after exit{}",
            if restart { " and the app restarted" } else { "" }
        ),
        Ok(false) => {}
        Err(e) => eprintln!(
            "[Microphone Utilities] could not schedule staged update: {:#}",
            e
        ),
    }
}

fn run_control_loop(
    rx: Receiver<ControlMsg>,
    processor: Arc<parking_lot::Mutex<Processor>>,
    state: Arc<SharedState>,
    profile_path: PathBuf,
    settings_path: PathBuf,
    startup_used: Vec<&'static str>,
) -> Result<()> {
    let start_now = features::now_unix();
    let mut tracker = match features::UsageTracker::load(&profile_path, start_now) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[Microphone Utilities] failed to load feature state: {:#}", e);
            state.running.store(false, Ordering::SeqCst);
            return Ok(());
        }
    };
    for id in &startup_used {
        tracker.mark_used(id, start_now);
    }
    // Only cache a settings signature together with a successful read of the
    // matching text; if the file changes during the read, the stored signature
    // is the pre-read one so the next tick detects the newer content.
    let mut last_settings = String::new();
    let mut last_settings_sig = None;
    if let Ok(text) = std::fs::read_to_string(&settings_path) {
        last_settings = text;
        last_settings_sig = file_signature(&settings_path);
    }
    let mut last_usage_probe: Option<Instant> = None;
    let mut last_noise_save = Instant::now();
    let mut last_auto_check: Option<Instant> = None;
    let mut last_update_poll: Option<Instant> = None;
    let mut update_restart_scheduled = false;
    let mut last_loopback_learn: Option<Instant> = None;

    while state.running.load(Ordering::SeqCst) {
        if crate::service::stop_requested() {
            eprintln!("[Microphone Utilities] service stop requested");
            state.running.store(false, Ordering::SeqCst);
            break;
        }
        if crate::instance::stop_requested(&profile_path) {
            eprintln!("[Microphone Utilities] stop requested by the app");
            state.running.store(false, Ordering::SeqCst);
            break;
        }
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(msg) => match msg {
                ControlMsg::Quit => {
                    state.running.store(false, Ordering::SeqCst);
                    break;
                }
                ControlMsg::ToggleBypass => {
                    let prev = state.bypass.fetch_xor(true, Ordering::SeqCst);
                    eprintln!("[Microphone Utilities] bypass = {}", !prev);
                }
                ControlMsg::SetBypass(v) => {
                    state.bypass.store(v, Ordering::SeqCst);
                    eprintln!("[Microphone Utilities] bypass = {}", v);
                }
                ControlMsg::ReloadSettings => {
                    match std::fs::read_to_string(&settings_path) {
                        Ok(text) => match toml::from_str::<Config>(&text) {
                            Ok(mut new_cfg) => {
                                new_cfg.sanitize();
                                if features::apply_gates(&mut new_cfg, tracker.state()).any() {
                                    eprintln!("[Microphone Utilities] settings reload kept uninstalled segments off.");
                                }
                                let needs_restart = {
                                    let p = processor.lock();
                                    let cur = &p.config;
                                    new_cfg.fft_len != cur.fft_len
                                        || new_cfg.hop != cur.hop
                                        || new_cfg.input != cur.input
                                        || new_cfg.output != cur.output
                                        || new_cfg.aec_enabled != cur.aec_enabled
                                        || new_cfg.aec_taps != cur.aec_taps
                                };
                                // Enabling AEC/loopback through a live reload must
                                // also start the WASAPI loopback capture thread.
                                if (new_cfg.aec_enabled || new_cfg.loopback_reference)
                                    && !state.loopback_started.swap(true, Ordering::SeqCst)
                                {
                                    if loopback::spawn_loopback(
                                        state.far_end.clone(),
                                        state.far_history.clone(),
                                        state.input_rate.clone(),
                                        state.loopback_stop.clone(),
                                    )
                                    .is_none()
                                    {
                                        state.loopback_started.store(false, Ordering::SeqCst);
                                    }
                                }
                                if needs_restart {
                                    *state.pending_config.lock() = Some(new_cfg);
                                    state.audio_restart.store(true, Ordering::SeqCst);
                                    eprintln!("[Microphone Utilities] reloaded settings on request (queued stream restart)");
                                } else {
                                    processor.lock().reconfigure(new_cfg);
                                    eprintln!("[Microphone Utilities] reloaded settings on request from {}", settings_path.display());
                                }
                                last_settings = text;
                                last_settings_sig = file_signature(&settings_path);
                            }
                            Err(e) => eprintln!("[Microphone Utilities] cannot reload settings: invalid settings.toml: {}", e),
                        },
                        Err(e) => eprintln!("[Microphone Utilities] cannot reload settings: {:#}", e),
                    }
                }
                ControlMsg::SetGainDb(v) if v.is_finite() => {
                    let v = v.clamp(-120.0, 120.0);
                    processor.lock().config.gain_db = v;
                    persist_live_change(&settings_path, &mut last_settings, |c| c.gain_db = v);
                }
                ControlMsg::SetGainDb(_) => {}
                ControlMsg::SetIsolation(v) if v.is_finite() => {
                    let v = v.clamp(0.0, 1.0);
                    if v > 0.0 && !tracker.state().is_installed("voice-isolation") {
                        eprintln!("[Microphone Utilities] isolation ignored: 'voice-isolation' feature is not installed.");
                    } else {
                        processor.lock().config.isolation = v;
                        persist_live_change(&settings_path, &mut last_settings, |c| c.isolation = v);
                    }
                }
                ControlMsg::SetIsolation(_) => {}
                ControlMsg::SetAutoLevel(v) => {
                    if v && !tracker.state().is_installed("auto-level") {
                        eprintln!("[Microphone Utilities] auto-level ignored: 'auto-level' feature is not installed.");
                    } else {
                        processor.lock().config.auto_level = v;
                        persist_live_change(&settings_path, &mut last_settings, |c| c.auto_level = v);
                        if v {
                            tracker.mark_used("auto-level", features::now_unix());
                        }
                    }
                }
                ControlMsg::SetPresence(v) => {
                    if v && !tracker.state().is_installed("stereo-presence") {
                        eprintln!("[Microphone Utilities] presence ignored: 'stereo-presence' feature is not installed.");
                    } else {
                        processor.lock().config.presence = v;
                        persist_live_change(&settings_path, &mut last_settings, |c| c.presence = v);
                        if v {
                            tracker.mark_used("stereo-presence", features::now_unix());
                        }
                    }
                }
                ControlMsg::SetPresenceStrength(v) if v.is_finite() => {
                    if !tracker.state().is_installed("stereo-presence") {
                        eprintln!("[Microphone Utilities] presence-strength ignored: 'stereo-presence' feature is not installed.");
                    } else {
                        let v = v.clamp(0.0, 1.0);
                        processor.lock().config.presence_strength = v;
                        persist_live_change(&settings_path, &mut last_settings, |c| c.presence_strength = v);
                    }
                }
                ControlMsg::SetPresenceStrength(_) => {}
                ControlMsg::LabelMe => {
                    if tracker.state().is_installed("voice-isolation") {
                        handle_live_label(&processor, &profile_path, true);
                    } else {
                        eprintln!("[Microphone Utilities] live label ignored: 'voice-isolation' feature is not installed.");
                    }
                }
                ControlMsg::LabelNotMe => {
                    if tracker.state().is_installed("voice-isolation") {
                        handle_live_label(&processor, &profile_path, false);
                    } else {
                        eprintln!("[Microphone Utilities] live label ignored: 'voice-isolation' feature is not installed.");
                    }
                }
                ControlMsg::SwitchProfile(name) => {
                    if tracker.state().is_installed("voice-isolation") {
                        match switch_profile_live(&processor, &profile_path, &settings_path, &mut last_settings, &name) {
                            Ok(profile) => {
                                tracker.mark_used("voice-isolation", features::now_unix());
                                eprintln!(
                                    "[Microphone Utilities] switched to profile '{}' ({} me frames, {} not-me frames)",
                                    name, profile.me_count, profile.not_me_count
                                );
                            }
                            Err(e) => eprintln!("[Microphone Utilities] profile switch failed: {:#}", e),
                        }
                    } else {
                        eprintln!("[Microphone Utilities] profile switch ignored: 'voice-isolation' feature is not installed.");
                    }
                }
                ControlMsg::SaveProfile(name) => {
                    if tracker.state().is_installed("voice-isolation") {
                        match crate::profiles::validate_name(&name) {
                            Ok(clean) => {
                                let snapshot = processor.lock().profile.clone();
                                match snapshot.save(&profile_path) {
                                    Ok(()) => match crate::profiles::save_named(&profile_path, &clean) {
                                        Ok(saved) => {
                                            // Mark the saved name as the active profile so
                                            // the tray, status, and next start agree.
                                            processor.lock().config.profile_name = clean.clone();
                                            persist_live_change(&settings_path, &mut last_settings, |c| {
                                                c.profile_name = clean.clone()
                                            });
                                            tracker.mark_used("voice-isolation", features::now_unix());
                                            eprintln!(
                                                "[Microphone Utilities] saved active profile as '{}' ({} me frames, {} not-me frames)",
                                                saved.name, saved.me_count, saved.not_me_count
                                            );
                                        }
                                        Err(e) => eprintln!("[Microphone Utilities] profile save failed: {:#}", e),
                                    },
                                    Err(e) => eprintln!("[Microphone Utilities] profile save failed: {:#}", e),
                                }
                            }
                            Err(e) => eprintln!("[Microphone Utilities] profile save failed: {:#}", e),
                        }
                    } else {
                        eprintln!("[Microphone Utilities] profile save ignored: 'voice-isolation' feature is not installed.");
                    }
                }
                ControlMsg::ResetNoiseFloor => {
                    let (key, bands, ema) = {
                        let mut p = processor.lock();
                        p.reset_noise_floor();
                        let (bands, ema) = p.export_noise_state();
                        (noise_profile::device_key(p.config.input.as_deref()), bands, ema)
                    };
                    // Drop the persisted snapshot for this device too (all-zero
                    // bands remove the entry) so a restart doesn't revive it.
                    if let Err(e) = noise_profile::save_device_entry(
                        &profile_path,
                        &key,
                        &bands,
                        ema,
                        features::now_unix(),
                    ) {
                        eprintln!(
                            "[Microphone Utilities] failed to clear saved adaptive noise profile: {:#}",
                            e
                        );
                    }
                    eprintln!("[Microphone Utilities] adaptive noise floor reset (all band gates open).");
                }
            },
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }

        let now = features::now_unix();

        // Hot-reload features.toml when edited externally (CLI or Feature Manager UI).
        match tracker.reload_if_changed(now) {
            Ok(true) => {
                eprintln!(
                    "[Microphone Utilities] reloaded feature state from {}",
                    features::state_path(&profile_path).display()
                );
                let wants_ipc = tracker.state().is_installed("ipc-control");
                if !wants_ipc && state.ipc_enabled.swap(false, Ordering::SeqCst) {
                    // Live IPC stops, but the processor keeps running: the app,
                    // tray, updater, and uninstaller use the local stop-request
                    // file, which does not need the optional IPC feature.
                    eprintln!("[Microphone Utilities] 'ipc-control' feature uninstalled; live IPC stopped. The processor keeps running; Stop still works from the app and tray.");
                }
                apply_gates_live(&processor, tracker.state());
            }
            Ok(false) => {}
            Err(e) => eprintln!("[Microphone Utilities] ignoring invalid features.toml: {:#}", e),
        }

        // Hot-reload settings.toml when edited externally. Check file metadata
        // first so the control loop does not read the file four times a second.
        let settings_sig = file_signature(&settings_path);
        if settings_sig.is_some() && settings_sig != last_settings_sig {
            if let Ok(text) = std::fs::read_to_string(&settings_path) {
                // Store the pre-read signature: if the file changed while it
                // was read, the next poll sees a different signature and
                // reads it again instead of keeping stale settings.
                last_settings_sig = settings_sig;
                if text != last_settings {
                    last_settings = text;
                    match toml::from_str::<Config>(&last_settings) {
                    Ok(mut new_cfg) => {
                        new_cfg.sanitize();
                        let gated = features::apply_gates(&mut new_cfg, tracker.state());
                        if gated.any() {
                            eprintln!(
                                "[Microphone Utilities] settings reload kept uninstalled segments off."
                            );
                        }
                        // Geometry (FFT plan + callback scratch) and audio
                        // device selectors require reopening the audio streams;
                        // queue the config for the audio supervisor and wake it.
                        let mut pending = state.pending_config.lock();
                        if let Some(queued) = pending.as_mut() {
                            *queued = new_cfg;
                            state.audio_restart.store(true, Ordering::SeqCst);
                            eprintln!(
                                "[Microphone Utilities] reloaded settings from {} (queued stream restart updated)",
                                settings_path.display()
                            );
                        } else {
                            let current = processor.lock().config.clone();
                            let needs_restart = new_cfg.fft_len != current.fft_len
                                || new_cfg.hop != current.hop
                                || new_cfg.input != current.input
                                || new_cfg.output != current.output
                                || new_cfg.aec_enabled != current.aec_enabled
                                || new_cfg.aec_taps != current.aec_taps;
                            if (new_cfg.aec_enabled || new_cfg.loopback_reference)
                                && !state.loopback_started.swap(true, Ordering::SeqCst)
                            {
                                if loopback::spawn_loopback(
                                    state.far_end.clone(),
                                    state.far_history.clone(),
                                    state.input_rate.clone(),
                                    state.loopback_stop.clone(),
                                )
                                .is_none()
                                {
                                    state.loopback_started.store(false, Ordering::SeqCst);
                                }
                            }
                            if needs_restart {
                                if new_cfg.fft_len != current.fft_len
                                    || new_cfg.hop != current.hop
                                {
                                    eprintln!(
                                        "[Microphone Utilities] live FFT frame/hop change ({}/{} -> {}/{}); reopening audio stream.",
                                        current.fft_len,
                                        current.hop,
                                        new_cfg.fft_len,
                                        new_cfg.hop
                                    );
                                } else {
                                    eprintln!(
                                        "[Microphone Utilities] live audio device change (input={:?}, output={:?}); reopening audio stream.",
                                        new_cfg.input, new_cfg.output
                                    );
                                }
                                *pending = Some(new_cfg);
                                state.audio_restart.store(true, Ordering::SeqCst);
                            } else {
                                processor.lock().reconfigure(new_cfg.clone());
                                eprintln!(
                                    "[Microphone Utilities] reloaded settings from {}",
                                    settings_path.display()
                                );
                            }
                        }
                    }
                    Err(e) => eprintln!("[Microphone Utilities] ignoring invalid settings.toml: {}", e),
                    }
                }
            }
        }

        // Automatic update checks and immediate-install handling. Network and
        // staging work run on the update thread; the control loop only polls
        // the small staging file every 2 seconds.
        if tracker.state().is_installed("auto-update")
            && last_update_poll
                .map(|t| t.elapsed() >= Duration::from_secs(2))
                .unwrap_or(true)
        {
            last_update_poll = Some(Instant::now());
            let (auto_update, update_mode) = {
                let p = processor.lock();
                (p.config.auto_update, p.config.update_mode.clone())
            };
            let pending_newer = update::has_newer_staged_update(&profile_path);
            if pending_newer && update_mode == "immediate" && !update_restart_scheduled {
                match update::apply_pending_after_exit(&profile_path, true) {
                    Ok(true) => {
                        eprintln!("[Microphone Utilities] installing update immediately and restarting...");
                        state.running.store(false, Ordering::SeqCst);
                        break;
                    }
                    Ok(false) => {}
                    Err(e) => {
                        eprintln!("[Microphone Utilities] immediate update install failed: {:#}", e);
                        update_restart_scheduled = true;
                    }
                }
            }
            if auto_update
                && !pending_newer
                && !update::is_busy()
                && last_auto_check
                    .map(|t| t.elapsed() >= update::auto_check_interval())
                    .unwrap_or(true)
            {
                last_auto_check = Some(Instant::now());
                match update::request_check(&profile_path) {
                    Ok(_) => tracker.mark_used("auto-update", now),
                    Err(e) => eprintln!("[Microphone Utilities] update check skipped: {:#}", e),
                }
            }
        }

        // Loopback reference learning: when enabled, system audio captured from
        // the default output is added to the voice profile as "not me" so the
        // isolator can reject speakers/headphones playing through the mic.
        if tracker.state().is_installed("loopback-reference")
            && last_loopback_learn
                .map(|t| t.elapsed() >= Duration::from_secs(10))
                .unwrap_or(true)
        {
            last_loopback_learn = Some(Instant::now());
            let (enabled, rate, fft_len, hop) = {
                let p = processor.lock();
                (
                    p.config.loopback_reference,
                    state.input_rate.load(Ordering::Relaxed),
                    p.config.fft_len,
                    p.config.hop,
                )
            };
            if enabled && rate >= 8000 {
                let samples = state.far_history.snapshot_latest((rate as usize * 2).min(96_000));
                if samples.len() >= (rate as usize / 2)
                    && loopback::block_rms_dbfs(&samples) > -48.0
                {
                    // Extract features unlocked so the audio callback never
                    // waits on FFT work, then apply the frames under the lock
                    // to the live profile so a concurrent live label (or a
                    // profile switch) is never overwritten by a stale clone.
                    let frames = loopback::collect_not_me_frames_with(&samples, rate, 90, fft_len, hop);
                    if !frames.is_empty() {
                        let updated = {
                            let mut p = processor.lock();
                            for (features, pitch) in &frames {
                                p.profile.update(features, *pitch, false);
                            }
                            p.profile.clone()
                        };
                        let added = frames.len();
                        match updated.save(&profile_path) {
                            Ok(()) => eprintln!(
                                "[Microphone Utilities] loopback reference: learned {} not-me frames from system audio",
                                added
                            ),
                            Err(e) => eprintln!(
                                "[Microphone Utilities] loopback learning saved no profile: {:#}",
                                e
                            ),
                        }
                        tracker.mark_used("loopback-reference", now);
                    }
                }
            }
        }

        // Persist the learned adaptive noise floor for the active input device
        // periodically so a room/microphone profile survives a crash/restart.
        if last_noise_save.elapsed() >= Duration::from_secs(60) {
            last_noise_save = Instant::now();
            let (key, learned, bands, ema) = {
                let p = processor.lock();
                let (bands, ema) = p.export_noise_state();
                (
                    noise_profile::device_key(p.config.input.as_deref()),
                    p.noise_snapshot().learned_bands,
                    bands,
                    ema,
                )
            };
            if learned > 0 {
                if let Err(e) =
                    noise_profile::save_device_entry(&profile_path, &key, &bands, ema, now)
                {
                    eprintln!(
                        "[Microphone Utilities] failed to save adaptive noise profile: {:#}",
                        e
                    );
                }
            }
        }

        // Record IPC feature usage promptly whenever an authenticated command arrives.
        if state.ipc_used.swap(false, Ordering::SeqCst) {
            tracker.mark_used("ipc-control", now);
        }

        // Heartbeat usage for features actively working in the live path.
        if last_usage_probe
            .map(|t| t.elapsed() >= Duration::from_secs(300))
            .unwrap_or(true)
        {
            last_usage_probe = Some(Instant::now());
            let (auto_level, presence, ml, vad, aec) = {
                let p = processor.lock();
                (
                    p.config.auto_level,
                    p.config.presence,
                    p.ml_active(),
                    p.neural_vad_active(),
                    p.config.aec_enabled,
                )
            };
            tracker.mark_used("voice-isolation", now);
            if auto_level {
                tracker.mark_used("auto-level", now);
            }
            if presence {
                tracker.mark_used("stereo-presence", now);
            }
            if ml {
                tracker.mark_used("neural-isolation", now);
            }
            if vad {
                tracker.mark_used("neural-vad", now);
            }
            if aec {
                tracker.mark_used("echo-cancellation", now);
            }
        }

        tracker.maybe_flush(now);
    }
    tracker.flush(features::now_unix());
    Ok(())
}

/// Enforce feature gates on the live processor config after a feature change.
fn apply_gates_live(
    processor: &Arc<parking_lot::Mutex<Processor>>,
    feature_state: &FeatureState,
) {
    let mut p = processor.lock();
    let mut cfg = p.config.clone();
    let changes = features::apply_gates(&mut cfg, feature_state);
    if changes.any() {
        p.reconfigure(cfg);
        eprintln!(
            "[Microphone Utilities] feature gates disabled uninstalled audio segments."
        );
    }
}

/// Switch the running processor to a saved named profile: persist the current
/// in-memory profile data to the active profile, then load the named profile
/// into the processor and settings.toml. Does not hold the DSP lock during I/O.
fn switch_profile_live(
    processor: &Arc<parking_lot::Mutex<Processor>>,
    profile_path: &std::path::Path,
    settings_path: &std::path::Path,
    last_settings: &mut String,
    name: &str,
) -> Result<VoiceProfile> {
    let name = profiles::validate_name(name)?;
    let target = profiles::load_named(profile_path, &name)?;
    // Persist the live profile (labels learned at runtime) before switching.
    let current = {
        let p = processor.lock();
        p.profile.clone()
    };
    if let Err(e) = current.save(profile_path) {
        eprintln!("[Microphone Utilities] could not save active profile before switch: {:#}", e);
    }
    {
        let mut p = processor.lock();
        p.profile = target.clone();
        p.config.profile_name = name.clone();
        p.reset_stream_state();
    }
    persist_live_change(settings_path, last_settings, |c| c.profile_name = name.clone());
    Ok(target)
}

/// Label the most recent voiced frame and persist the profile without holding
/// the DSP lock during disk I/O.
fn handle_live_label(
    processor: &Arc<parking_lot::Mutex<Processor>>,
    profile_path: &std::path::Path,
    is_me: bool,
) {
    let snapshot = {
        let mut p = processor.lock();
        let labeled = if is_me {
            p.mark_last_as_me()
        } else {
            p.mark_last_as_not_me()
        };
        if labeled { Some(p.profile.clone()) } else { None }
    };
    let kind = if is_me { "ME" } else { "NOT ME" };
    match snapshot {
        Some(profile) => match profile.save(profile_path) {
            Ok(()) => eprintln!("[Microphone Utilities] labeled recent audio as {} and updated profile", kind),
            Err(e) => eprintln!(
                "[Microphone Utilities] labeled recent audio as {}, but failed to save profile: {:#}",
                kind, e
            ),
        },
        None => eprintln!("[Microphone Utilities] no recent voiced audio frame to label as {}", kind),
    }
}

/// Persist a single live control change to `settings.toml` without baking
/// one-off CLI overrides into the file for this run.
/// Cheap change detector for settings.toml (size + modification time).
fn file_signature(path: &std::path::Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn persist_live_change(
    settings_path: &std::path::Path,
    last_settings: &mut String,
    mutate: impl FnOnce(&mut Config),
) {
    match Config::update_settings(settings_path, mutate) {
        Ok(_) => {
            *last_settings = std::fs::read_to_string(settings_path).unwrap_or_default();
        }
        Err(e) => eprintln!("[Microphone Utilities] failed to save settings: {:#}", e),
    }
}

#[cfg(test)]
mod cli_tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn update_mode_command_does_not_collide_with_global_mode_flag() {
        let cli = Cli::try_parse_from(["microphone-utilities", "update", "mode", "immediate"])
            .expect("update mode should parse");
        assert!(matches!(
            cli.command,
            Some(Command::Update {
                action: Some(UpdateAction::Mode {
                    timing: UpdateModeArg::Immediate
                })
            })
        ));
        assert_eq!(cli.mode, RunMode::Background);

        let cli = Cli::try_parse_from([
            "microphone-utilities",
            "--mode",
            "tray",
            "update",
            "mode",
            "next-launch",
        ])
        .expect("global --mode with update mode should parse");
        assert_eq!(cli.mode, RunMode::Tray);
        assert!(matches!(
            cli.command,
            Some(Command::Update {
                action: Some(UpdateAction::Mode {
                    timing: UpdateModeArg::NextLaunch
                })
            })
        ));

        assert!(Cli::try_parse_from(["microphone-utilities", "update", "mode", "bogus"]).is_err());
        assert!(Cli::try_parse_from(["microphone-utilities", "install", "--no-open"]).is_err());
        assert!(
            Cli::try_parse_from(["microphone-utilities", "install", "--ui", "--no-open"]).is_ok()
        );
    }

    #[test]
    fn new_diagnostic_commands_parse() {
        let cli = Cli::try_parse_from(["microphone-utilities", "doctor", "--json"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Doctor { json: true })));
        let cli = Cli::try_parse_from(["microphone-utilities", "settings", "--json"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Settings { json: true, check: false, .. })));
        let cli = Cli::try_parse_from(["microphone-utilities", "settings", "--check"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Settings { json: false, check: true, .. })));
        let cli = Cli::try_parse_from(["microphone-utilities", "profile", "score", "in.wav", "--json"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Profile { action: ProfileAction::Score { ref file, json: true, csv: false } }) if file.to_string_lossy() == "in.wav"
        ));
    }

    #[test]
    fn v122_new_commands_and_flags_parse() {
        let cli = Cli::try_parse_from(["microphone-utilities", "info", "--json"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Info { json: true })));
        let cli = Cli::try_parse_from(["microphone-utilities", "noise", "status", "--json"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Noise { action: Some(NoiseAction::Status { json: true }) })));
        let cli = Cli::try_parse_from(["microphone-utilities", "noise", "reset", "--all"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Noise { action: Some(NoiseAction::Reset { all: true, json: false }) })));
        let cli = Cli::try_parse_from(["microphone-utilities", "models"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Models { action: None })));
        let cli = Cli::try_parse_from(["microphone-utilities", "models", "test", "--model", "a.muml", "--json"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Models { action: Some(ModelAction::Test { model: Some(ref p), vad_model: None, json: true }) }) if p.to_string_lossy() == "a.muml"));
        let cli = Cli::try_parse_from(["microphone-utilities", "settings", "--path"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Settings { path: true, .. })));
        let cli = Cli::try_parse_from(["microphone-utilities", "settings", "--export", "out.toml"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Settings { export: Some(ref p), .. }) if p.to_string_lossy() == "out.toml"));
        let cli = Cli::try_parse_from(["microphone-utilities", "settings", "--import", "in.toml"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Settings { import: Some(ref p), .. }) if p.to_string_lossy() == "in.toml"));
        let cli = Cli::try_parse_from(["microphone-utilities", "settings", "--reset"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Settings { reset: true, .. })));
        assert!(Cli::try_parse_from(["microphone-utilities", "settings", "--reset", "--import", "x.toml"]).is_err());
        assert!(Cli::try_parse_from(["microphone-utilities", "settings", "--json", "--path"]).is_err());
        let cli = Cli::try_parse_from(["microphone-utilities", "profile", "compare", "active", "office", "--json"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Profile { action: ProfileAction::Compare { ref a, ref b, json: true } }) if a == "active" && b == "office"));
        let cli = Cli::try_parse_from(["microphone-utilities", "profile", "score", "folder", "--csv"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Profile { action: ProfileAction::Score { csv: true, json: false, .. } })));
        assert!(Cli::try_parse_from(["microphone-utilities", "profile", "score", "x.wav", "--csv", "--json"]).is_err());
        let cli = Cli::try_parse_from(["microphone-utilities", "features", "list", "--json"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Features { action: Some(FeaturesAction::List { json: true }) })));
        let cli = Cli::try_parse_from(["microphone-utilities", "features", "explain", "autostart"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Features { action: Some(FeaturesAction::Explain { id: Some(ref s) }) }) if s == "autostart"));
        let cli = Cli::try_parse_from(["microphone-utilities", "features", "audit", "--fix"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Features { action: Some(FeaturesAction::Audit { fix: true }) })));
        let cli = Cli::try_parse_from(["microphone-utilities", "features", "recommend", "--off", "--json"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Features { action: Some(FeaturesAction::Recommend { off: true, json: true, .. }) })));
        let cli = Cli::try_parse_from(["microphone-utilities", "--quiet", "settings", "--json"]).unwrap();
        assert!(cli.quiet);
    }

    #[test]
    fn model_header_probe_and_json_helpers_work() {
        let sp = parse_muml_header(ml::BUILTIN_SPEAKER_MODEL).unwrap();
        assert_eq!((sp.layers, sp.input, sp.output, sp.act_hidden, sp.act_out), (2, 30, 25, 1, 2));
        let vd = parse_muml_header(ml::BUILTIN_VAD_MODEL).unwrap();
        assert_eq!((vd.output, vd.act_out), (1, 2));
        assert!(parse_muml_header(b"not a model").is_err());
        let mut bad = ml::BUILTIN_VAD_MODEL.to_vec();
        let last = bad.len() - 1;
        bad[last] ^= 0xff;
        assert!(parse_muml_header(&bad).is_err());
        let rate = 16_000u32;
        let speech = synth_speech_a(1.5, rate);
        let noise = synth_room_noise(1.5, rate);
        let cfg = Config::default();
        let sf = dsp_model_frames(&cfg, &speech, rate);
        let nf = dsp_model_frames(&cfg, &noise, rate);
        assert!(sf.len() > 50 && nf.len() > 50, "DSP should extract frames: {} / {}", sf.len(), nf.len());
        let probe = probe_model(
            None,
            ml::BUILTIN_SPEAKER_MODEL,
            ml::ML_MASK_BANDS + 1,
            "speaker",
            &sf,
            &nf,
        )
        .unwrap();
        assert!(probe.separated, "built-in speaker model must separate synthetic speech from noise");
        let prob = probe.voice_prob.unwrap();
        assert!((0.55..=1.0).contains(&prob), "speech voice_prob {prob}");
        assert!((0.0..=1.0).contains(&probe.mask_mean.unwrap()));
        assert!(probe.noise_voice_prob.unwrap() < 0.2);
        let json = model_probe_json(&probe);
        assert!(json.contains("\"voice_prob\"") && json.contains("\"layers\": 2"));
        assert!(json.contains("\"noise_voice_prob\"") && json.contains("\"separated\": true"));
        let vad = probe_model(None, ml::BUILTIN_VAD_MODEL, 1, "vad", &sf, &nf).unwrap();
        assert!(vad.separated, "built-in VAD must separate synthetic speech from noise");
        assert!((0.0..=1.0).contains(&vad.vad.unwrap()));
        assert!(probe_model(None, ml::BUILTIN_VAD_MODEL, ml::ML_MASK_BANDS + 1, "speaker", &sf, &nf).is_err());
        // Install-kind marker classification: setup EXE writes `<version>#<pid>-<nanos>`.
        assert_eq!(classify_install_marker("msi"), "msi");
        assert_eq!(classify_install_marker("1.2.3#4242-123456789"), "setup");
        assert_eq!(classify_install_marker("setup"), "setup");
        assert_eq!(classify_install_marker("other"), "installed");
        assert_eq!(classify_install_marker("  "), "portable/development");
    }

    #[test]
    fn score_csv_and_compare_and_recommendation_json_helpers() {
        // CSV rows use RFC 4180 quoting for fields with commas/quotes.
        let _ = csv_field("plain");
        let report = ScoreReport {
            file: "a,\"b\".wav".into(), profile_path: "p.toml".into(), trained: true, pitch_known: true,
            sample_rate: 16000, duration_seconds: 1.5, frames_scored: 10, frames_skipped: 2,
            p10: 0.1, p50: 0.5, p90: 0.9, mean: 0.5, spectral_p50: 0.6,
            in_range: 8, out_range: 1, unknown_pitch: 1, pass80: 2, pass50: 5, low20: 3,
            verdict: "mixed, noisy".into(), profile_version: 3, me_count: 7, not_me_count: 2,
            pmin: 85.0, pmax: 320.0,
        };
        let row = score_csv_row(&report);
        assert!(row.starts_with("\"a,\"\"b\"\".wav\",16000,1.500,10,2,0.100,0.500,0.900,0.500,0.600,8,1,1,2,5,3,\"mixed, noisy\""), "got {row}");
        assert_eq!(score_csv_header().split(',').count(), 17);
        assert!(score_csv_row(&report).ends_with("\"mixed, noisy\""));
        let json = score_json_pretty(&report);
        assert!(json.contains("\"duration_seconds\": 1.500"));
        assert!(score_json_compact(&report).starts_with('{') && score_json_compact(&report).ends_with('}'));
        let mut a = VoiceProfile::default();
        let mut b = VoiceProfile::default();
        a.me_mean[0] = 1.0;
        b.me_mean[0] = 1.0;
        let (diff, cos) = profile_vector_diff(&a, &b);
        assert!(diff.abs() < 1e-6);
        assert!((cos - 1.0).abs() < 1e-5);
        b.me_mean[0] = -1.0;
        let (diff2, cos2) = profile_vector_diff(&a, &b);
        assert!(diff2 > 0.0);
        assert!((cos2 + 1.0).abs() < 1e-5);
        let state = FeatureState::default_all(1);
        let now = 100 * features::DAY_SECS;
        let rec = recommendation_json(&state, now, Some(10));
        assert!(rec.contains("\"preview_days\": 10"));
        assert!(rec.contains("\"count\":"));
        assert!(recommendation_json(&state, 2, None).contains("\"preview_days\": null"));
    }

    #[test]
    fn score_wav_import_settings_and_backup_round_trip() {
        let dir = std::env::temp_dir().join(format!("mu_v122_cli_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let profile_path = dir.join("profile.toml");
        let profile = VoiceProfile::default();
        let report = score_wav(&profile, &profile_path, std::path::Path::new("fixtures/speech-a-room-clean.wav"), &Config::default()).unwrap();
        assert_eq!(report.sample_rate, 16000);
        assert!(report.duration_seconds > 2.5);
        assert!(report.frames_scored + report.frames_skipped > 100);
        assert_eq!(report.verdict, "profile is not trained yet");
        // Import sanitizes values, rejects bad input, and backs up the old file.
        let dest = dir.join("settings.toml");
        std::fs::write(&dest, "gain_db = 1.0\n").unwrap();
        let src = dir.join("import.toml");
        std::fs::write(&src, "gain_db = 5.0\nisolation = 99.0\nunknown_key = 1\n").unwrap();
        let msg = import_settings_file(&dest, &src).unwrap();
        assert!(msg.contains("1 value(s) clamped/normalized: isolation"), "got {msg}");
        assert!(msg.contains("unknown keys ignored: unknown_key"));
        let loaded = Config::load(&dest).unwrap();
        assert_eq!(loaded.gain_db, 5.0);
        assert_eq!(loaded.isolation, 1.0);
        assert_eq!(std::fs::read_to_string(dir.join("settings.toml.bak")).unwrap(), "gain_db = 1.0\n");
        let bad = dir.join("bad.toml");
        std::fs::write(&bad, "gain_db = not-a-number\n").unwrap();
        assert!(import_settings_file(&dest, &bad).is_err());
        assert_eq!(Config::load(&dest).unwrap().gain_db, 5.0, "failed import must not change settings");
        assert!(import_settings_file(&dest, &dest).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_helpers_escape_and_serialize_settings() {
        assert_eq!(json_escape_text("a\"b\\c\nd\te"), "a\\\"b\\\\c\\nd\\te");
        assert_eq!(json_escape_text("\u{0001}"), "\\u0001");
        assert_eq!(json_opt(&None), "null");
        assert_eq!(json_opt(&Some("C:\\mic".to_string())), "\"C:\\\\mic\"");
        let mut cfg = Config::default();
        cfg.profile_name = "desk\"quoted".to_string();
        cfg.update_mode = "next-launch".to_string();
        cfg.input = Some("Mic \"USB\"".to_string());
        let json = config_to_json(&cfg);
        assert!(json.starts_with('{') && json.trim_end().ends_with('}'));
        assert!(json.contains("\"profile_name\": \"desk\\\"quoted\""));
        assert!(json.contains("\"input\": \"Mic \\\"USB\\\"\""));
        assert!(json.contains("\"isolation\": 0.92"));
        assert!(json.contains("\"output\": null"));
        // Every non-quoted `"key":` appears exactly once (no duplicate/typo keys).
        let mut keys: Vec<&str> = json
            .lines()
            .filter_map(|l| l.trim().strip_prefix('"').and_then(|r| r.split('"').next()))
            .collect();
        let total = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), total, "duplicate JSON key in settings output");
        assert!(total >= 35, "expected all settings fields, got {total}");
    }
}
