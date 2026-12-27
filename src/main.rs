use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use crossbeam_channel::{bounded, Receiver, Sender};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    Arc,
};
use std::thread;
use std::time::Duration;

mod audio;
mod autostart;
mod calibrate;
mod config;
mod dsp;
mod instance;
mod ipc;
mod profile;
#[cfg(feature = "tray")]
mod tray;

use config::Config;
use dsp::Processor;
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

    /// Append daemon logs to this file (rotated at 5 MB); only applies to --daemon.
    #[arg(long, global = true, value_name = "PATH")]
    pub log_file: Option<PathBuf>,

    /// Install a per-user Windows logon auto-start entry (HKCU Run) and exit.
    #[arg(long, global = true)]
    pub install_autostart: bool,

    /// Remove the per-user Windows auto-start entry and exit.
    #[arg(long, global = true)]
    pub uninstall_autostart: bool,

    /// Output peak ceiling in dBFS for the brickwall limiter (default -0.5).
    #[arg(long, global = true, allow_hyphen_values = true)]
    pub limiter_dbfs: Option<f32>,

    /// Print detailed DSP/CPU telemetry every second instead of every 5 seconds.
    #[arg(long, global = true)]
    pub stats: bool,

    /// Persist the effective settings (including CLI overrides) to settings.toml.
    #[arg(long, global = true)]
    pub save_settings: bool,

    /// Path to config/profile directory file (default: %APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml).
    #[arg(long, global = true)]
    pub profile: Option<PathBuf>,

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
    /// Show resolved settings (settings.toml + CLI overrides).
    Settings,
    /// Send a live control command to a running instance over localhost IPC.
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
    /// Run the live processor (default if no subcommand given).
    Run,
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
    pub telemetry: Arc<AudioTelemetry>,
}

impl SharedState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            bypass: AtomicBool::new(false),
            running: AtomicBool::new(true),
            telemetry: Arc::new(AudioTelemetry::default()),
        })
    }
}

/// Profile-writing commands (enroll, label, calibrate) must not run while a live
/// processor is active: the live instance holds the profile in memory and saves
/// it on exit, which would overwrite external profile changes.
fn acquire_profile_writer() -> Result<instance::InstanceGuard> {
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
        cfg.save(&settings_path)?;
        println!("Saved settings to {}", settings_path.display());
    }
    Ok((profile_path, settings_path, cfg))
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.install_autostart {
        autostart::install()?;
        return Ok(());
    }
    if cli.uninstall_autostart {
        autostart::uninstall()?;
        return Ok(());
    }
    if cli.daemon
        && matches!(cli.command, None | Some(Command::Run))
        && autostart::detach(cli.log_file.as_deref())?
    {
        return Ok(());
    }

    let profile_path = config::resolve_profile_path(cli.profile.clone())?;

    match cli.command.clone().unwrap_or(Command::Run) {
        Command::ListDevices => {
            audio::list_devices()?;
        }
        Command::Enroll { seconds, sample_out } => {
            let _instance = acquire_profile_writer()?;
            let (_, _, cfg) = resolve_config(&cli)?;
            let mut profile = VoiceProfile::load_or_default(&profile_path)?;
            audio::enroll(cfg.input.as_deref(), &mut profile, seconds, sample_out)?;
            profile.save(&profile_path)?;
            println!("Profile saved to {}", profile_path.display());
        }
        Command::Label { file, as_ } => {
            let _instance = acquire_profile_writer()?;
            let mut profile = VoiceProfile::load_or_default(&profile_path)?;
            let (label_is_me, name) = match as_ {
                LabelKind::Me => (true, "me"),
                LabelKind::NotMe => (false, "not-me"),
            };
            profile.learn_from_wav(&file, label_is_me)?;
            profile.save(&profile_path)?;
            println!("Learned sample as '{}' and updated profile at {}", name, profile_path.display());
        }
        Command::ProfileInfo => {
            let profile = VoiceProfile::load_or_default(&profile_path)?;
            println!("{}", profile.summary(&profile_path));
        }
        Command::Settings => {
            let (_, path, cfg) = resolve_config(&cli)?;
            println!("Settings file: {}", path.display());
            println!("Profile file : {}", profile_path.display());
            println!("{}", toml::to_string_pretty(&cfg)?);
        }
        Command::Send { args } => {
            ipc::send_command(&args, &config::ipc_token_path(&profile_path), cli.token.as_deref())?;
        }
        Command::Process { in_file, out_file } => {
            let (_, _, cfg) = resolve_config(&cli)?;
            let profile = VoiceProfile::load_or_default(&profile_path)?;
            audio::process_wav(&in_file, &out_file, &profile, cfg)?;
        }
        Command::Calibrate => {
            let _instance = acquire_profile_writer()?;
            let (_, _, cfg) = resolve_config(&cli)?;
            let mut profile = VoiceProfile::load_or_default(&profile_path)?;
            let input = cfg.input.clone();
            calibrate::run_calibrate(input.as_deref(), cfg, &mut profile, &profile_path)?;
        }
        Command::Run => {
            let (_, settings_path, cfg) = resolve_config(&cli)?;
            run_processor(cli, profile_path, settings_path, cfg)?;
        }
    }

    Ok(())
}

fn run_processor(cli: Cli, profile_path: PathBuf, settings_path: PathBuf, cfg: Config) -> Result<()> {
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
    let profile = VoiceProfile::load_or_default(&profile_path)?;
    if !profile.is_trained() {
        eprintln!(
            "[Microphone Utilities] No voice profile found yet. Run `microphone-utilities enroll` first for best isolation. \
             Continuing with generic voice detection."
        );
    } else {
        eprintln!("[Microphone Utilities] Loaded voice profile: {}", profile_path.display());
    }

    let state = SharedState::new();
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

    // Spawn audio engine
    let audio_state = state.clone();
    let audio_processor = processor.clone();
    let audio_cli = cli.clone();
    let audio_cfg = cfg.clone();
    let audio_handle = thread::Builder::new()
        .name("mic-audio".into())
        .spawn(move || {
            if let Err(e) = audio::run_live(audio_cli, audio_cfg, audio_processor, audio_state.clone()) {
                eprintln!("[Microphone Utilities] audio error: {:#}", e);
                audio_state.running.store(false, Ordering::SeqCst);
            }
        })
        .context("failed to spawn audio thread")?;

    // Start localhost IPC control server (`microphone-utilities send ...`).
    let token_path = config::ipc_token_path(&profile_path);
    let ipc_handle = ipc::start_server(state.clone(), tx.clone(), processor.clone(), token_path.clone())?;

    eprintln!("[Microphone Utilities] Running. Press Ctrl+C to stop.");
    eprintln!("  mode={:?} gain_db={} auto_level={} isolation={} presence={} limiter={} dBFS stats={} ipc=127.0.0.1:{}",
        cli.mode, cfg.gain_db, cfg.auto_level, cfg.isolation, cfg.presence, cfg.limiter_dbfs, cli.stats, ipc::IPC_PORT);
    if ipc_handle.is_some() {
        eprintln!("  IPC token: {} (read by `send` automatically, or pass --token <TOKEN>)", token_path.display());
    }

    match cli.mode {
        RunMode::Background => {
            run_control_loop(rx, processor.clone(), state.clone(), profile_path.clone(), settings_path.clone())?;
        }
        RunMode::Tray => {
            #[cfg(feature = "tray")]
            {
                // Control loop runs on a dedicated thread while the tray event loop owns the main thread.
                let loop_state = state.clone();
                let loop_processor = processor.clone();
                let loop_profile = profile_path.clone();
                let loop_settings = settings_path.clone();
                let loop_handle = thread::Builder::new()
                    .name("mu-control".into())
                    .spawn(move || {
                        let _ = run_control_loop(rx, loop_processor, loop_state, loop_profile, loop_settings);
                    })
                    .context("failed to spawn control loop thread")?;
                let tray_result = tray::run_tray(state.clone(), tx.clone(), processor.clone(), settings_path.clone());
                state.running.store(false, Ordering::SeqCst);
                // Let the control loop finish any in-flight save before closing.
                let _ = loop_handle.join();
                tray_result?;
            }
            #[cfg(not(feature = "tray"))]
            {
                eprintln!("[Microphone Utilities] Tray mode requested but binary was built without --features tray. Running in background mode.");
                run_control_loop(rx, processor.clone(), state.clone(), profile_path.clone(), settings_path.clone())?;
            }
        }
    }

    state.running.store(false, Ordering::SeqCst);
    // Join the IPC thread so it removes the per-run token file deterministically.
    if let Some(handle) = ipc_handle {
        if handle.join().is_err() {
            let _ = std::fs::remove_file(&token_path);
        }
    }
    let _ = audio_handle.join();
    // Live control changes were already persisted to settings.toml as they
    // happened; only the (possibly refined) profile needs saving on exit.
    {
        let p = processor.lock();
        if let Err(e) = p.profile.save(&profile_path) {
            eprintln!("[Microphone Utilities] failed to save profile on exit: {:#}", e);
        }
    }

    eprintln!("[Microphone Utilities] Stopped.");
    Ok(())
}

fn run_control_loop(
    rx: Receiver<ControlMsg>,
    processor: Arc<parking_lot::Mutex<Processor>>,
    state: Arc<SharedState>,
    profile_path: PathBuf,
    settings_path: PathBuf,
) -> Result<()> {
    let mut last_settings = std::fs::read_to_string(&settings_path).unwrap_or_default();
    while state.running.load(Ordering::SeqCst) {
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
                    processor.lock().config.isolation = v;
                    persist_live_change(&settings_path, &mut last_settings, |c| c.isolation = v);
                }
                ControlMsg::SetIsolation(_) => {}
                ControlMsg::SetAutoLevel(v) => {
                    processor.lock().config.auto_level = v;
                    persist_live_change(&settings_path, &mut last_settings, |c| c.auto_level = v);
                }
                ControlMsg::SetPresence(v) => {
                    processor.lock().config.presence = v;
                    persist_live_change(&settings_path, &mut last_settings, |c| c.presence = v);
                }
                ControlMsg::SetPresenceStrength(v) if v.is_finite() => {
                    let v = v.clamp(0.0, 1.0);
                    processor.lock().config.presence_strength = v;
                    persist_live_change(&settings_path, &mut last_settings, |c| c.presence_strength = v);
                }
                ControlMsg::SetPresenceStrength(_) => {}
                ControlMsg::LabelMe => handle_live_label(&processor, &profile_path, true),
                ControlMsg::LabelNotMe => handle_live_label(&processor, &profile_path, false),
            },
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }

        // Hot-reload settings.toml when edited externally.
        if let Ok(text) = std::fs::read_to_string(&settings_path) {
            if text != last_settings {
                last_settings = text;
                match toml::from_str::<Config>(&last_settings) {
                    Ok(mut new_cfg) => {
                        new_cfg.sanitize();
                        processor.lock().config = new_cfg;
                        eprintln!("[Microphone Utilities] reloaded settings from {}", settings_path.display());
                    }
                    Err(e) => eprintln!("[Microphone Utilities] ignoring invalid settings.toml: {}", e),
                }
            }
        }
    }
    Ok(())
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
fn persist_live_change(
    settings_path: &std::path::Path,
    last_settings: &mut String,
    mutate: impl FnOnce(&mut Config),
) {
    match Config::load(settings_path) {
        Ok(mut on_disk) => {
            mutate(&mut on_disk);
            match on_disk.save(settings_path) {
                Ok(()) => {
                    *last_settings = std::fs::read_to_string(settings_path).unwrap_or_default();
                }
                Err(e) => eprintln!("[Microphone Utilities] failed to save settings: {:#}", e),
            }
        }
        Err(e) => eprintln!("[Microphone Utilities] not persisting live change: {:#}", e),
    }
}
