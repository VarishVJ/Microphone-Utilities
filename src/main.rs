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
    #[arg(long, value_enum, default_value_t = RunMode::Background)]
    pub mode: RunMode,

    /// Input device name (substring match). Default: system default input.
    #[arg(long)]
    pub input: Option<String>,

    /// Output device name (substring match). Default: system default output.
    /// Tip: set this to a virtual cable input (e.g. VB-CABLE) and use that cable as your mic in apps.
    #[arg(long)]
    pub output: Option<String>,

    /// Extra gain in dB applied to your voice after processing (can be very large or negative).
    #[arg(long, default_value_t = 0.0)]
    pub gain_db: f32,

    /// Auto-level target RMS in dBFS (lower = quieter). Typical: -18 to -12.
    #[arg(long, default_value_t = -16.0)]
    pub target_dbfs: f32,

    /// Disable automatic dynamic leveling (AGC is on by default).
    #[arg(long)]
    pub no_auto_level: bool,

    /// How aggressively to suppress non-voice audio (0.0 = off, 1.0 = hard gate).
    #[arg(long, default_value_t = 0.92)]
    pub isolation: f32,

    /// Disable stereo presence enhancement (on by default).
    #[arg(long)]
    pub no_presence: bool,

    /// Path to config/profile file.
    #[arg(long)]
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
    /// Run the live processor (default if no subcommand given).
    Run,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum LabelKind {
    Me,
    NotMe,
}

#[derive(Debug, Clone)]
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

fn main() -> Result<()> {
    let cli = Cli::parse();
    let config_path = config::resolve_profile_path(cli.profile.clone())?;

    match cli.command.clone().unwrap_or(Command::Run) {
        Command::ListDevices => {
            audio::list_devices()?;
        }
        Command::Enroll { seconds, sample_out } => {
            let mut profile = VoiceProfile::load(&config_path).unwrap_or_default();
            audio::enroll(&cli, &mut profile, seconds, sample_out)?;
            profile.save(&config_path)?;
            println!("Profile saved to {}", config_path.display());
        }
        Command::Label { file, as_ } => {
            let mut profile = VoiceProfile::load(&config_path).unwrap_or_default();
            let (label_is_me, name) = match as_ {
                LabelKind::Me => (true, "me"),
                LabelKind::NotMe => (false, "not-me"),
            };
            profile.learn_from_wav(&file, label_is_me)?;
            profile.save(&config_path)?;
            println!("Learned sample as '{}' and updated profile at {}", name, config_path.display());
        }
        Command::ProfileInfo => {
            let profile = VoiceProfile::load(&config_path).unwrap_or_default();
            println!("{}", profile.summary(&config_path));
        }
        Command::Run => {
            run_processor(cli, config_path)?;
        }
    }

    Ok(())
}

fn run_processor(cli: Cli, config_path: PathBuf) -> Result<()> {
    let profile = VoiceProfile::load(&config_path).unwrap_or_default();
    if !profile.is_trained() {
        eprintln!(
            "[Microphone Utilities] No voice profile found yet. Run `Microphone Utilities enroll` first for best isolation. \
             Continuing with generic voice detection."
        );
    } else {
        eprintln!("[Microphone Utilities] Loaded voice profile: {}", config_path.display());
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

    // Build processor config
    let mut cfg = Config::default();
    cfg.gain_db = cli.gain_db;
    cfg.target_dbfs = cli.target_dbfs;
    cfg.auto_level = !cli.no_auto_level;
    cfg.isolation = cli.isolation.clamp(0.0, 1.0);
    cfg.presence = !cli.no_presence;

    let status = (cfg.auto_level, cfg.isolation, cfg.presence);
    let processor = Arc::new(parking_lot::Mutex::new(Processor::new(cfg, profile)));

    // Spawn audio engine
    let audio_state = state.clone();
    let audio_processor = processor.clone();
    let audio_cli = cli.clone();
    let audio_handle = thread::Builder::new()
        .name("mic-audio".into())
        .spawn(move || {
            if let Err(e) = audio::run_live(audio_cli, audio_processor, audio_state) {
                eprintln!("[Microphone Utilities] audio error: {:#}", e);
            }
        })
        .context("failed to spawn audio thread")?;

    eprintln!("[Microphone Utilities] Running. Press Ctrl+C to stop.");
    eprintln!("  mode={:?} gain_db={} auto_level={} isolation={} presence={}",
        cli.mode, cli.gain_db, status.0, status.1, status.2);

    match cli.mode {
        RunMode::Background => {
            run_control_loop(rx, processor.clone(), state.clone(), config_path.clone())?;
        }
        RunMode::Tray => {
            #[cfg(feature = "tray")]
            {
                // Tray runs on main thread on Windows; forward control messages.
                tray::run_tray(state.clone(), tx.clone(), processor.clone(), config_path.clone())?;
            }
            #[cfg(not(feature = "tray"))]
            {
                eprintln!("[Microphone Utilities] Tray mode requested but binary was built without --features tray. Running in background mode.");
                run_control_loop(rx, processor.clone(), state.clone(), config_path.clone())?;
            }
        }
    }

    state.running.store(false, Ordering::SeqCst);
    let _ = audio_handle.join();
    // Save profile on exit (it may have been refined live)
    let prof = processor.lock().profile.clone();
    if let Err(e) = prof.save(&config_path) {
        eprintln!("[Microphone Utilities] failed to save profile on exit: {:#}", e);
    }
    eprintln!("[Microphone Utilities] Stopped.");
    Ok(())
}

fn run_control_loop(
    rx: Receiver<ControlMsg>,
    processor: Arc<parking_lot::Mutex<Processor>>,
    state: Arc<SharedState>,
    config_path: PathBuf,
) -> Result<()> {
    while state.running.load(Ordering::SeqCst) {
        match rx.recv_timeout(Duration::from_millis(200)) {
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
                    let _ = p.profile.save(&config_path);
                    eprintln!("[Microphone Utilities] labeled recent audio as ME and updated profile");
                }
                ControlMsg::LabelNotMe => {
                    let mut p = processor.lock();
                    p.mark_last_as_not_me();
                    let _ = p.profile.save(&config_path);
                    eprintln!("[Microphone Utilities] labeled recent audio as NOT ME and updated profile");
                }
            },
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
}
