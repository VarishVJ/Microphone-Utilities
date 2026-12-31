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
        /// Print settings as JSON.
        #[arg(long)]
        json: bool,
        /// Validate settings.toml: unknown keys, normalized or clamped values, parse errors.
        #[arg(long)]
        check: bool,
    },
    /// Run health checks (profile, settings, features, models, audio, install, IPC, updates).
    Doctor {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Send a live control command to a running instance over local IPC.
    Send {
        /// Command and arguments, e.g. "me", "not-me", "bypass", "gain 6", "status".
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        args: Vec<String>,
    },
    /// Offline WAV -> WAV processing with the exact same DSP pipeline.
    Process {
        /// Input WAV file.
        #[arg(value_name = "IN_WAV")]
        in_file: PathBuf,
        /// Output WAV file.
        #[arg(value_name = "OUT_WAV")]
        out_file: PathBuf,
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
    List,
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
    /// Score a WAV file against the active profile and show the score distribution.
    Score {
        /// WAV file to score.
        file: PathBuf,
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Export the current voice profile to a TOML file.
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
        println!("Saved settings to {}", settings_path.display());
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
            audio::enroll(cfg.input.as_deref(), &mut profile, seconds, sample_out)?;
            profile.save(&profile_path)?;
            features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
            println!("Profile saved to {}", profile_path.display());
        }
        Command::Label { file, as_ } => {
            features::require_installed(&profile_path, "voice-isolation")?;
            let _instance = acquire_profile_writer()?;
            let mut profile = VoiceProfile::load_or_default(&profile_path)?;
            let (label_is_me, name) = match as_ {
                LabelKind::Me => (true, "me"),
                LabelKind::NotMe => (false, "not-me"),
            };
            profile.learn_from_wav(&file, label_is_me)?;
            profile.save(&profile_path)?;
            features::mark_features_used(&profile_path, &["voice-isolation"], now)?;
            println!("Learned sample as '{}' and updated profile at {}", name, profile_path.display());
        }
        Command::ProfileInfo => {
            let profile = VoiceProfile::load_or_default(&profile_path)?;
            println!("{}", profile.summary(&profile_path));
        }
        Command::Profile { action } => match action {
            ProfileAction::Score { file, json } => {
                let (_, _, mut cfg) = resolve_config(&cli)?;
                let feature_state = FeatureState::load_or_default(&profile_path, now)?;
                features::apply_gates(&mut cfg, &feature_state);
                let profile = VoiceProfile::load_or_default(&profile_path)?;
                run_profile_score(&profile, &profile_path, &file, &cfg, json)?;
            }
            ProfileAction::Export { file } => {
                if !profile_path.exists() {
                    anyhow::bail!(
                        "no voice profile found at {}; enroll or import one first",
                        profile_path.display()
                    );
                }
                let profile = VoiceProfile::load(&profile_path)?;
                profile.export_to(&file)?;
                println!(
                    "Exported voice profile ({} me frames, {} not-me frames) to {}",
                    profile.me_count,
                    profile.not_me_count,
                    file.display()
                );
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
        Command::Bench { dir, json, seconds } => {
            bench::run_bench(dir.as_deref(), json, seconds)?;
        }
        Command::Service { action } => match action {
            ServiceAction::Install => service::install()?,
            ServiceAction::Uninstall => service::uninstall()?,
            ServiceAction::Status => service::status()?,
        },
        Command::Settings { json, check } => {
            // Run the checker BEFORE resolving the full config so a parse error
            // is reported by the check summary instead of failing inside
            // Config::load with a bare error. With `--json --check`, print the
            // check result first and then the effective JSON if it passed.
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
        Command::Features { action } => match action.unwrap_or(FeaturesAction::List) {
            FeaturesAction::List => {
                let state = FeatureState::load_or_default(&profile_path, now)?;
                print!("{}", features::format_state_summary(&profile_path, &state, now));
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
            FeaturesAction::Recommend { days, off, on, never, clear_never, reset_usage } => {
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
                if enabled.is_some() || never_list.is_some() || reset_usage {
                    let msg = features::update_recommendation_settings(
                        &profile_path,
                        enabled,
                        None,
                        never_list,
                        reset_usage,
                        now,
                    )?;
                    println!("{}", msg);
                }
                let state = FeatureState::load_or_default(&profile_path, now)?;
                print_recommendation_list(&state, now, days);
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
        Command::Process { in_file, out_file } => {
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
                let summary = audio::process_wav_directory(&in_file, &out_file, &profile, cfg)?;
                println!(
                    "Batch complete: {}/{} files processed into {}",
                    summary.succeeded,
                    summary.total,
                    out_file.display()
                );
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
                audio::process_wav(&in_file, &effective_out, &profile, cfg)?;
                features::mark_features_used(&profile_path, &used, now)?;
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
                    // A running processor keeps the executable locked. Ask it
                    // to quit and wait for its instance mutex before scheduling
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
            "  \"language\": \"{}\",\n  \"ml_enabled\": {},\n  \"ml_strength\": {:.2},\n  \"ml_model\": {},\n",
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
        json_escape_text(&cfg.profile_name), json_escape_text(&cfg.language), b(cfg.ml_enabled),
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

/// `profile score FILE`: show how the active profile scores every frame of a
/// WAV file. Helps diagnose enrollment quality and noisy rooms without a mic.
fn run_profile_score(
    profile: &VoiceProfile,
    profile_path: &std::path::Path,
    file: &std::path::Path,
    cfg: &Config,
    json: bool,
) -> Result<()> {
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
    let pct = |sorted: &[f32], p: f32| -> f32 {
        if sorted.is_empty() { return 0.0; }
        let idx = (((sorted.len() - 1) as f32) * p).round() as usize;
        sorted[idx.min(sorted.len() - 1)]
    };
    let mean_of = |v: &[f32]| -> f32 { if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 } };
    scores.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    spectral.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = scores.len();
    let median = pct(&scores, 0.5);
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
    if json {
        println!(
            "{{\n  \"file\": \"{}\",\n  \"profile\": \"{}\",\n  \"trained\": {},\n  \"sample_rate\": {},\n  \"frames_scored\": {},\n  \"frames_skipped\": {},\n  \"score\": {{\"p10\": {:.3}, \"p50\": {:.3}, \"p90\": {:.3}, \"mean\": {:.3}}},\n  \"spectral_p50\": {:.3},\n  \"pitch\": {{\"in_range\": {}, \"out_of_range\": {}, \"unknown\": {}}},\n  \"frames_at_least\": {{\"0.8\": {}, \"0.5\": {}, \"below_0.2\": {}}},\n  \"verdict\": \"{}\"\n}}",
            json_escape_text(&file.display().to_string()),
            json_escape_text(&profile_path.display().to_string()),
            trained, rate, n, skipped,
            pct(&scores, 0.1), median, pct(&scores, 0.9), mean_of(&scores),
            pct(&spectral, 0.5), in_range, out_range, unknown_pitch, pass80, pass50, low20,
            json_escape_text(verdict)
        );
    } else {
        println!("Profile score for {}", file.display());
        println!("  Profile        : {} (schema v{}, {} me frames, {} not-me frames)", profile_path.display(), profile.version, profile.me_count, profile.not_me_count);
        println!("  Status         : {}", if trained { "trained" } else { "untrained (enroll your voice first)" });
        if pitch_known {
            println!("  Pitch range    : {:.0}-{:.0} Hz", pmin, pmax);
        }
        println!("  Frames scored  : {} ({} skipped as quiet)", n, skipped);
        if n > 0 {
            println!("  Score          : p10={:.2}  median={:.2}  p90={:.2}  mean={:.2}", pct(&scores, 0.1), median, pct(&scores, 0.9), mean_of(&scores));
            println!("  Spectral only  : median={:.2}", pct(&spectral, 0.5));
            println!("  Pitch          : {} in range, {} out of range, {} unknown", in_range, out_range, unknown_pitch);
            println!("  Frame shares   : >=0.80: {:.0}%  >=0.50: {:.0}%  <0.20: {:.0}%", 100.0 * pass80 as f32 / n as f32, 100.0 * pass50 as f32 / n as f32, 100.0 * low20 as f32 / n as f32);
        }
        println!("  Verdict        : {}", verdict);
    }
    Ok(())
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
        Some(Ok(kind)) if !kind.trim().is_empty() => doctor_push(&mut checks, "install", "PASS", format!("installed copy ({})", kind.trim())),
        _ => doctor_push(&mut checks, "install", "WARN", "portable/development copy (no .mu-install marker beside the executable)".to_string()),
    }
    // 10. Updates.
    match update::staged_update(&profile_path) {
        Some(s) => doctor_push(&mut checks, "update", "WARN", format!("update v{} is staged and will install per update_mode '{}'", s.version, cfg.update_mode)),
        None => doctor_push(&mut checks, "update", "PASS", format!("no staged update (current v{}, auto-update {})", env!("CARGO_PKG_VERSION"), if cfg.auto_update { "on" } else { "off" })),
    }
    // 11. Debug capture folder.
    let dbg = config::debug_capture_dir(profile_path);
    let dbg_count = std::fs::read_dir(&dbg).map(|it| it.flatten().filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("wav")).count()).unwrap_or(0);
    doctor_push(&mut checks, "debug-capture", "PASS", if dbg_count > 0 { format!("{} snippet(s) in {}", dbg_count, dbg.display()) } else { "off (no debug snippets saved)".to_string() });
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
    eprintln!("[Microphone Utilities] Running. Press Ctrl+C to stop.");
    eprintln!("  mode={:?} gain_db={} auto_level={} isolation={} presence={} limiter={} dBFS true_peak_limiter={} transient_suppression={} fft={} hop={} adaptive_noise={} noise_strength={} noise_attack={} stats={} ipc={}",
        cli.mode, cfg.gain_db, cfg.auto_level, cfg.isolation, cfg.presence, cfg.limiter_dbfs, cfg.true_peak_limiter, cfg.transient_suppression, cfg.fft_len, cfg.hop, cfg.adaptive_noise_floor, cfg.adaptive_noise_strength, cfg.adaptive_noise_attack, cli.stats, ipc_banner);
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
    let _ = ipc::request_command(
        &["quit".to_string()],
        &config::ipc_token_path(profile_path),
        None,
    );
    for _ in 0..80 {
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
                    // With live control removed the app can no longer stop the
                    // processor. Stop it cleanly instead of leaving it running
                    // without a stop control; the user can reinstall and start it.
                    eprintln!("[Microphone Utilities] 'ipc-control' feature uninstalled; live IPC stopped and the processor will now stop. Reinstall live control and start it again.");
                    state.running.store(false, Ordering::SeqCst);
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
            let (enabled, rate) = {
                let p = processor.lock();
                (p.config.loopback_reference, state.input_rate.load(Ordering::Relaxed))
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
                    let frames = loopback::collect_not_me_frames(&samples, rate, 90);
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
        assert!(matches!(cli.command, Some(Command::Settings { json: true, check: false })));
        let cli = Cli::try_parse_from(["microphone-utilities", "settings", "--check"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Settings { json: false, check: true })));
        let cli = Cli::try_parse_from(["microphone-utilities", "profile", "score", "in.wav", "--json"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Profile { action: ProfileAction::Score { ref file, json: true } }) if file.to_string_lossy() == "in.wav"
        ));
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
