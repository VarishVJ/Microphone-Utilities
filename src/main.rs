use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use crossbeam_channel::{bounded, Receiver, Sender};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread;
use std::time::Duration;

mod audio;
mod config;
mod dsp;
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
    ToggleBypass,
    LabelMe,
    LabelNotMe,
    Quit,
}

pub struct SharedState {
    pub bypass: AtomicBool,
    pub running: AtomicBool,
}

impl SharedState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            bypass: AtomicBool::new(false),
            running: AtomicBool::new(true),
        })
    }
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
    let profile_path = config::resolve_profile_path(cli.profile.clone())?;
    let settings_path = config::settings_path(&profile_path);

    match cli.command.clone().unwrap_or(Command::Run) {
        Command::ListDevices => {
            audio::list_devices()?;
        }
        Command::Enroll { seconds, sample_out } => {
            let cfg = Config::load(&settings_path)?;
            let mut profile = VoiceProfile::load(&profile_path).unwrap_or_default();
            audio::enroll(cfg.input.as_deref(), &mut profile, seconds, sample_out)?;
            profile.save(&profile_path)?;
            println!("Profile saved to {}", profile_path.display());
        }
        Command::Label { file, as_ } => {
            let mut profile = VoiceProfile::load(&profile_path).unwrap_or_default();
            let (label_is_me, name) = match as_ {
                LabelKind::Me => (true, "me"),
                LabelKind::NotMe => (false, "not-me"),
            };
            profile.learn_from_wav(&file, label_is_me)?;
            profile.save(&profile_path)?;
            println!("Learned sample as '{}' and updated profile at {}", name, profile_path.display());
        }
        Command::ProfileInfo => {
            let profile = VoiceProfile::load(&profile_path).unwrap_or_default();
            println!("{}", profile.summary(&profile_path));
        }
        Command::Settings => {
            let (_, path, cfg) = resolve_config(&cli)?;
            println!("Settings file: {}", path.display());
            println!("Profile file : {}", profile_path.display());
            println!("{}", toml::to_string_pretty(&cfg)?);
        }
        Command::Send { args } => {
            ipc::send_command(&args)?;
        }
        Command::Process { in_file, out_file } => {
            let (_, _, cfg) = resolve_config(&cli)?;
            let profile = VoiceProfile::load(&profile_path).unwrap_or_default();
            audio::process_wav(&in_file, &out_file, &profile, cfg)?;
        }
        Command::Run => {
            let (_, _, cfg) = resolve_config(&cli)?;
            run_processor(cli, profile_path, settings_path, cfg)?;
        }
    }

    Ok(())
}

fn run_processor(cli: Cli, profile_path: PathBuf, settings_path: PathBuf, cfg: Config) -> Result<()> {
    let profile = VoiceProfile::load(&profile_path).unwrap_or_default();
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
    ipc::start_server(state.clone(), tx.clone(), processor.clone())?;

    eprintln!("[Microphone Utilities] Running. Press Ctrl+C to stop.");
    eprintln!("  mode={:?} gain_db={} auto_level={} isolation={} presence={} limiter={} dBFS stats={} ipc=127.0.0.1:{}",
        cli.mode, cfg.gain_db, cfg.auto_level, cfg.isolation, cfg.presence, cfg.limiter_dbfs, cli.stats, ipc::IPC_PORT);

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
                thread::Builder::new()
                    .name("mu-control".into())
                    .spawn(move || {
                        let _ = run_control_loop(rx, loop_processor, loop_state, loop_profile, loop_settings);
                    })
                    .context("failed to spawn control loop thread")?;
                tray::run_tray(state.clone(), tx.clone(), processor.clone(), settings_path.clone())?;
            }
            #[cfg(not(feature = "tray"))]
            {
                eprintln!("[Microphone Utilities] Tray mode requested but binary was built without --features tray. Running in background mode.");
                run_control_loop(rx, processor.clone(), state.clone(), profile_path.clone(), settings_path.clone())?;
            }
        }
    }

    state.running.store(false, Ordering::SeqCst);
    let _ = audio_handle.join();
    // Save profile and settings on exit (they may have been refined/changed live).
    {
        let p = processor.lock();
        if let Err(e) = p.profile.save(&profile_path) {
            eprintln!("[Microphone Utilities] failed to save profile on exit: {:#}", e);
        }
        if let Err(e) = p.config.save(&settings_path) {
            eprintln!("[Microphone Utilities] failed to save settings on exit: {:#}", e);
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
                ControlMsg::SetGainDb(v) => processor.lock().config.gain_db = v,
                ControlMsg::SetIsolation(v) => processor.lock().config.isolation = v.clamp(0.0, 1.0),
                ControlMsg::SetAutoLevel(v) => processor.lock().config.auto_level = v,
                ControlMsg::SetPresence(v) => processor.lock().config.presence = v,
                ControlMsg::LabelMe => {
                    let mut p = processor.lock();
                    p.mark_last_as_me();
                    let _ = p.profile.save(&profile_path);
                    eprintln!("[Microphone Utilities] labeled recent audio as ME and updated profile");
                }
                ControlMsg::LabelNotMe => {
                    let mut p = processor.lock();
                    p.mark_last_as_not_me();
                    let _ = p.profile.save(&profile_path);
                    eprintln!("[Microphone Utilities] labeled recent audio as NOT ME and updated profile");
                }
            },
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }

        // Hot-reload settings.toml when edited externally.
        if let Ok(text) = std::fs::read_to_string(&settings_path) {
            if text != last_settings {
                last_settings = text;
                match toml::from_str::<Config>(&last_settings) {
                    Ok(new_cfg) => {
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
