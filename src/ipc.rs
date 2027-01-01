use crate::dsp::Processor;
use crate::{ControlMsg, SharedState};
use anyhow::{anyhow, Context, Result};
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use rand::RngCore;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Localhost-only control port used on non-Windows platforms and as a fallback
/// when the Windows named pipe cannot be created.
pub const IPC_PORT: u16 = 47891;
const AUTH_TIMEOUT: Duration = Duration::from_secs(2);

/// Per-user pipe name. The DACL on the pipe restricts access to the current
/// user, so other local users cannot connect at all; the per-run token remains
/// as an additional check.
pub fn pipe_security_sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

pub fn pipe_name_for(sid: &str) -> String {
    let clean: String = sid
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let clean = if clean.is_empty() { "user".to_string() } else { clean };
    format!("\\\\.\\pipe\\MicrophoneUtilities-{clean}")
}

pub fn endpoint_name() -> String {
    #[cfg(windows)]
    {
        win::current_pipe_name()
    }
    #[cfg(not(windows))]
    {
        format!("127.0.0.1:{IPC_PORT}")
    }
}

pub fn start_server(
    state: Arc<SharedState>,
    tx: Sender<ControlMsg>,
    processor: Arc<Mutex<Processor>>,
    token_path: PathBuf,
) -> Result<Option<thread::JoinHandle<()>>> {
    #[cfg(windows)]
    {
        // Prefer the per-user named pipe (no fixed port). If pipe setup fails
        // for any reason, fall back to the authenticated localhost listener.
        match win::start_pipe_server(
            state.clone(),
            tx.clone(),
            processor.clone(),
            token_path.clone(),
        ) {
            Ok(Some(handle)) => return Ok(Some(handle)),
            Ok(None) => {}
            Err(e) => eprintln!(
                "[Microphone Utilities] named-pipe IPC unavailable ({}); falling back to localhost port {}",
                e, IPC_PORT
            ),
        }
    }
    start_tcp_server(state, tx, processor, token_path)
}

fn start_tcp_server(
    state: Arc<SharedState>,
    tx: Sender<ControlMsg>,
    processor: Arc<Mutex<Processor>>,
    token_path: PathBuf,
) -> Result<Option<thread::JoinHandle<()>>> {
    let listener = match TcpListener::bind(("127.0.0.1", IPC_PORT)) {
        Ok(l) => l,
        Err(e) => {
            // Do not leave a stale token from a crashed/earlier run when IPC is unavailable.
            let _ = std::fs::remove_file(&token_path);
            eprintln!("[Microphone Utilities] IPC disabled (port {} unavailable: {})", IPC_PORT, e);
            return Ok(None);
        }
    };
    let token = match generate_token(&token_path) {
        Ok(t) => t,
        Err(e) => {
            let _ = std::fs::remove_file(&token_path);
            return Err(e);
        }
    };

    listener.set_nonblocking(true).context("failed to set IPC listener non-blocking")?;
    // Set the live flag *before* spawning the accept loop; otherwise the new
    // thread can observe false and exit immediately, removing the token.
    state.ipc_enabled.store(true, Ordering::SeqCst);
    let spawn_state = state.clone();
    let thread_token_path = token_path.clone();
    let handle = match thread::Builder::new()
        .name("mu-ipc".into())
        .spawn(move || {
            while spawn_state.running.load(Ordering::SeqCst)
                && spawn_state.ipc_enabled.load(Ordering::SeqCst)
            {
                match listener.accept() {
                    Ok((s, _)) => {
                        let conn_state = spawn_state.clone();
                        let conn_tx = tx.clone();
                        let conn_processor = processor.clone();
                        let conn_token = token.clone();
                        if let Err(e) = thread::Builder::new()
                            .name("mu-ipc-conn".into())
                            .spawn(move || {
                                if let Err(e) = handle_tcp_connection(
                                    s,
                                    &conn_state,
                                    &conn_tx,
                                    &conn_processor,
                                    &conn_token,
                                ) {
                                    eprintln!("[Microphone Utilities] IPC connection error: {:#}", e);
                                }
                            })
                        {
                            eprintln!("[Microphone Utilities] failed to spawn IPC worker: {}", e);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(50));
                    }
                    Err(e) => eprintln!("[Microphone Utilities] IPC accept error: {}", e),
                }
            }
            let _ = std::fs::remove_file(&thread_token_path);
        })
    {
        Ok(h) => h,
        Err(e) => {
            state.ipc_enabled.store(false, Ordering::SeqCst);
            let _ = std::fs::remove_file(&token_path);
            return Err(e).context("failed to spawn IPC thread");
        }
    };
    Ok(Some(handle))
}

fn generate_token(token_path: &Path) -> Result<String> {
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{:02x}", b)).collect();
    write_token_file(token_path, &token)?;
    Ok(token)
}

fn write_token_file(path: &Path, token: &str) -> Result<()> {
    // Atomic replace so a crash can never leave a half-written token file.
    crate::config::write_atomic(path, token)
        .with_context(|| format!("failed to write IPC token {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn load_token(token_override: Option<&str>, token_path: &Path) -> Result<String> {
    if let Some(t) = token_override {
        return Ok(t.trim().to_string());
    }
    if let Ok(t) = std::env::var("MU_IPC_TOKEN") {
        if !t.trim().is_empty() {
            return Ok(t.trim().to_string());
        }
    }
    std::fs::read_to_string(token_path)
        .map(|s| s.trim().to_string())
        .with_context(|| format!("could not read IPC token from {}; pass --token <TOKEN> or set MU_IPC_TOKEN", token_path.display()))
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() { return false; }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) { diff |= x ^ y; }
    diff == 0
}

/// Shared command execution used by both TCP and named-pipe transports.
fn handle_lines(
    lines: &[String],
    token: &str,
    state: &Arc<SharedState>,
    tx: &Sender<ControlMsg>,
    processor: &Arc<Mutex<Processor>>,
) -> Vec<String> {
    let mut responses = Vec::new();
    let Some(auth_line) = lines.first() else {
        return vec!["auth failed".into()];
    };
    let provided = auth_line.trim().strip_prefix("auth ").unwrap_or("");
    if !constant_time_eq(provided, token) {
        return vec!["auth failed".into()];
    }
    responses.push("ok".into());
    let cmd_raw = lines.get(1).map(|s| s.trim()).unwrap_or("");
    let cmd = cmd_raw.to_ascii_lowercase();
    if !cmd_raw.is_empty() {
        state.ipc_used.store(true, Ordering::SeqCst);
    }
    let mut response = if cmd == "ping" {
        format!("pong version={}", env!("CARGO_PKG_VERSION"))
    } else if cmd == "version" {
        format!("version={}", env!("CARGO_PKG_VERSION"))
    } else if cmd == "latency" {
        let p = processor.lock();
        let fft = p.config.fft_len;
        let hop = p.config.hop;
        // Algorithmic lookahead: one analysis window minus one hop, at 48 kHz.
        let lookahead_ms = (fft.saturating_sub(hop)) as f32 / 48.0;
        let t = &state.telemetry;
        format!(
            "latency fft={} hop={} overlap={}x lookahead_ms={:.1} measured_ms={:.1} buffered={} peak_buf={} underruns={}",
            fft,
            hop,
            if hop == 0 { 0 } else { fft / hop },
            lookahead_ms,
            t.latency_us.load(Ordering::Relaxed) as f32 / 1000.0,
            t.buffered_frames.load(Ordering::Relaxed),
            t.peak_buffered_frames.load(Ordering::Relaxed),
            t.underruns.load(Ordering::Relaxed),
        )
    } else if cmd == "features" || cmd == "features-list" {
        match crate::features::FeatureState::load_or_default(
            &state.profile_path,
            crate::features::now_unix(),
        ) {
            Ok(feature_state) => format!("features={}", feature_state.installed.join(",")),
            Err(e) => format!("features unavailable: {:#}", e),
        }
    } else if cmd == "help" {
        "commands: status, stats, ping, version, latency, features-list, noise-status, noise-reset, profiles, profile NAME, profile-save NAME, me, not-me, label me|not-me, bypass [on|off], gain N, isolation N, auto-level on|off, presence on|off, presence-strength N, reload, quit".into()
    } else if cmd == "status" || cmd == "stats" {
        let p = processor.lock();
        let t = &state.telemetry;
        let pitch = p.last_pitch.unwrap_or(0.0);
        format!(
            "bypass={} voice_prob={:.2} rms_dbfs={:.1} pitch={:.0} gain_db={:.1} target_dbfs={:.1} auto_level={} isolation={:.2} presence={} frames={} dsp_us={:.1} lat_ms={:.0} buf={}/{} peak_buf={} underruns={} ml={} ml_prob={:.2} neural_vad={} aec={} erle_db={:.1} score={:.2} spectral={:.2} vad={:.2} noise_dbfs={:.1} noise_gate={:.2} iso_gain={:.2} profile_gain={:.2} out_gain={:.2} profile={}",
            state.bypass.load(Ordering::SeqCst),
            p.last_voice_prob,
            p.last_rms_dbfs,
            pitch,
            p.config.gain_db,
            p.config.target_dbfs,
            p.config.auto_level,
            p.config.isolation,
            p.config.presence,
            p.frames_processed,
            p.avg_processing_us,
            t.latency_us.load(Ordering::Relaxed) as f32 / 1000.0,
            t.buffered_frames.load(Ordering::Relaxed),
            t.max_buffered_frames.load(Ordering::Relaxed),
            t.peak_buffered_frames.load(Ordering::Relaxed),
            t.underruns.load(Ordering::Relaxed),
            p.ml_active(),
            p.last_ml_prob,
            p.neural_vad_active(),
            p.config.aec_enabled,
            f32::from_bits(state.aec_erle_db.load(Ordering::Relaxed)),
            p.last_profile_score,
            p.last_profile_spectral,
            p.last_vad,
            p.last_noise_dbfs,
            p.last_noise_gate,
            p.last_isolation_gain,
            p.last_profile_gain,
            p.last_output_gain,
            p.config.profile_name.replace(char::is_whitespace, "_"),
        )
    } else if cmd == "noise-status" || cmd == "noise_status" || cmd == "noise-snapshot" {
        let p = processor.lock();
        let snap = p.noise_snapshot();
        format!(
            "noise_bands_learned={}/24 noise_gate_mean={:.3} noise_ema_dbfs={:.1} adaptive={} strength={:.2} attack={:.3}",
            snap.learned_bands,
            snap.mean_gate,
            snap.noise_ema_dbfs,
            p.config.adaptive_noise_floor,
            p.config.adaptive_noise_strength,
            p.config.adaptive_noise_attack,
        )
    } else if cmd == "profiles" || cmd == "profile-list" {
        let dir = crate::profiles::profiles_dir(&state.profile_path);
        let mut names = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let path = e.path();
                if path.extension().and_then(|x| x.to_str()) == Some("toml") {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        // Ignore stray files that are not valid profile names.
                        if crate::profiles::validate_name(stem).is_ok() {
                            names.push(stem.to_string());
                        }
                    }
                }
            }
        }
        names.sort();
        format!("profiles={}", names.join(","))
    } else if let Some(msg) = parse_command(cmd_raw) {
        // Validate named-profile switches before queueing so a missing profile
        // is reported as an error instead of a false "ok".
        let invalid_profile = match &msg {
            ControlMsg::SwitchProfile(name) => crate::profiles::load_named(&state.profile_path, name)
                .err()
                .map(|e| format!("error: {:#}", e)),
            _ => None,
        };
        match invalid_profile {
            Some(err) => err,
            None => match tx.send(msg) {
                Ok(_) => "ok".into(),
                Err(_) => "control channel closed".into(),
            },
        }
    } else {
        "unknown command (try `help`: me, not-me, label me|not-me, bypass [on|off], gain N, isolation N, auto-level on|off, presence on|off, presence-strength N, noise-reset, noise-status, profile NAME, profile-save NAME, profiles, features-list, latency, ping, version, reload, status, quit)".into()
    };
    responses.push(response);
    responses
}

fn handle_tcp_connection(
    stream: TcpStream,
    state: &Arc<SharedState>,
    tx: &Sender<ControlMsg>,
    processor: &Arc<Mutex<Processor>>,
    token: &str,
) -> Result<()> {
    // Accepted sockets can inherit non-blocking mode from the listener on
    // Windows; force blocking here so the auth/command reads don't race.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(AUTH_TIMEOUT));
    let _ = stream.set_write_timeout(Some(AUTH_TIMEOUT));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut out = stream.try_clone()?;

    let mut lines = Vec::new();
    let mut auth_line = String::new();
    if reader.read_line(&mut auth_line)? > 0 {
        lines.push(auth_line.trim().to_string());
    }
    let responses = handle_lines(&lines, token, state, tx, processor);
    if responses.first().map(|s| s.as_str()) != Some("ok") {
        writeln!(out, "auth failed")?;
        return Ok(());
    }
    writeln!(out, "ok")?;
    let mut line = String::new();
    reader.read_line(&mut line)?;
    lines.push(line.trim().to_string());
    // Re-run the full protocol with both lines so response formatting stays in
    // one place; skip the duplicate auth reply.
    let responses = handle_lines(&lines, token, state, tx, processor);
    if let Some(resp) = responses.get(1) {
        writeln!(out, "{}", resp)?;
    }
    Ok(())
}

/// Send one command to a running processor and return its response line
/// without printing it (used by the native app's live status/control panel).
pub fn request_command(args: &[String], token_path: &Path, token_override: Option<&str>) -> Result<String> {
    if args.is_empty() {
        return Err(anyhow!(
            "usage: microphone-utilities send <me|not-me|bypass [on|off]|gain N|isolation N|auto-level on|off|presence on|off|presence-strength N|noise-reset|noise-status|profile NAME|profile-save NAME|profiles|features-list|latency|ping|version|reload|help|status|quit>"
        ));
    }
    if args.iter().any(|a| a.contains(['\r', '\n'])) {
        return Err(anyhow!("IPC command arguments cannot contain newlines"));
    }
    let token = load_token(token_override, token_path)?;
    let command = args.join(" ");
    #[cfg(windows)]
    {
        match win::pipe_request(&token, &command) {
            Ok(line) => return finish_response(&command, line),
            Err(pipe_err) => {
                // Fall back to the localhost port only when a server chose the
                // TCP fallback (e.g. named-pipe setup failed).
                match tcp_request(&token, &command) {
                    Ok(line) => return finish_response(&command, line),
                    Err(tcp_err) => {
                        return Err(anyhow!(
                            "could not connect to running Microphone Utilities over the named pipe ({}) or 127.0.0.1:{} ({})",
                            pipe_err,
                            IPC_PORT,
                            tcp_err
                        ));
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        let line = tcp_request(&token, &command)?;
        finish_response(&command, line)
    }
}

fn finish_response(command: &str, line: String) -> Result<String> {
    let line = line.trim().to_string();
    if line.starts_with("unknown command")
        || line.starts_with("auth failed")
        || line.starts_with("control channel closed")
        || line.starts_with("error:")
    {
        return Err(anyhow!("IPC command '{}' failed: {}", command, line));
    }
    Ok(line)
}

/// Stop a running processor and wait for it to release the single-instance
/// mutex. The authenticated IPC `quit` command is tried first; a stop-request
/// file is always written as well, so Stop also works when the optional
/// `ipc-control` feature is not installed and no IPC listener is running.
/// Returns `Ok(())` when no processor is running or it exited in time.
pub fn stop_processor(profile_path: &Path, timeout: Duration) -> Result<()> {
    #[cfg(windows)]
    if !crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
        crate::instance::clear_stop_request(profile_path);
        return Ok(());
    }
    let token = crate::config::ipc_token_path(profile_path);
    let _ = request_command(&["quit".to_string()], &token, None);
    crate::instance::request_stop(profile_path)?;
    #[cfg(windows)]
    {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline
            && crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME)
        {
            thread::sleep(Duration::from_millis(100));
        }
        if crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            return Err(anyhow!(
                "the processor did not stop within {} s",
                timeout.as_secs()
            ));
        }
        crate::instance::clear_stop_request(profile_path);
    }
    #[cfg(not(windows))]
    {
        // Unix has no cross-process named mutex to wait on. The stop-request
        // file is polled by the running processor's control loop; a stale file
        // is harmless because StopRequestGuard clears it when a processor starts.
        let _ = timeout;
    }
    Ok(())
}

fn tcp_request(token: &str, command: &str) -> Result<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", IPC_PORT))
        .with_context(|| format!("could not connect to running Microphone Utilities on 127.0.0.1:{}", IPC_PORT))?;
    let _ = stream.set_read_timeout(Some(AUTH_TIMEOUT));
    let _ = stream.set_write_timeout(Some(AUTH_TIMEOUT));
    writeln!(stream, "auth {}", token)?;
    let mut response = String::new();
    let mut reader = BufReader::new(stream.try_clone()?);
    if reader.read_line(&mut response)? == 0 {
        return Err(anyhow!("IPC server closed the connection during authentication"));
    }
    if response.trim() != "ok" {
        return Err(anyhow!("IPC authentication failed: {}", response.trim()));
    }
    writeln!(stream, "{}", command)?;
    response.clear();
    if reader.read_line(&mut response)? == 0 {
        return Err(anyhow!("IPC server closed the connection without a response"));
    }
    Ok(response.trim().to_string())
}

pub fn send_command(args: &[String], token_path: &Path, token_override: Option<&str>) -> Result<()> {
    let line = request_command(args, token_path, token_override)?;
    println!("{}", line);
    Ok(())
}

/// Parsed fields of the `status` IPC response, shown in the native app.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveStatus {
    pub bypass: bool,
    pub voice_prob: f32,
    pub rms_dbfs: f32,
    pub gain_db: f32,
    pub target_dbfs: f32,
    pub auto_level: bool,
    pub isolation: f32,
    pub presence: bool,
    pub frames: u64,
    pub dsp_us: f32,
    pub lat_ms: f32,
    pub buffer: String,
    pub peak_buf: u64,
    pub underruns: u64,
    /// Detected pitch in Hz (0 when none).
    pub pitch_hz: f32,
    pub ml_active: bool,
    pub ml_prob: f32,
    pub neural_vad: bool,
    pub aec: bool,
    pub erle_db: f32,
    pub profile: String,
    /// Calibrated profile match score of the last frame (0..1) and its
    /// spectral-only component (before the pitch gate).
    pub score: f32,
    pub spectral: f32,
    /// VAD (0..1), learned noise estimate (dBFS), frame noise gate (0..1).
    pub vad: f32,
    pub noise_dbfs: f32,
    pub noise_gate: f32,
    /// Smoothed isolation frame gain, profile band-mask mean, final output gain.
    pub iso_gain: f32,
    pub profile_gain: f32,
    pub out_gain: f32,
}

/// Parse one `status` response line (`key=value` pairs). Returns `None` when the
/// line is not a status response.
pub fn parse_status_line(line: &str) -> Option<LiveStatus> {
    let mut st = LiveStatus::default();
    let mut saw_any = false;
    for token in line.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        saw_any = true;
        let bool_value = || matches!(value, "true" | "1");
        match key {
            "bypass" => st.bypass = bool_value(),
            "voice_prob" => st.voice_prob = value.parse().unwrap_or(0.0),
            "rms_dbfs" => st.rms_dbfs = value.parse().unwrap_or(0.0),
            "pitch" | "pitch_hz" => st.pitch_hz = value.parse().unwrap_or(0.0),
            "gain_db" => st.gain_db = value.parse().unwrap_or(0.0),
            "target_dbfs" => st.target_dbfs = value.parse().unwrap_or(0.0),
            "auto_level" => st.auto_level = bool_value(),
            "isolation" => st.isolation = value.parse().unwrap_or(0.0),
            "presence" => st.presence = bool_value(),
            "frames" => st.frames = value.parse().unwrap_or(0),
            "dsp_us" => st.dsp_us = value.parse().unwrap_or(0.0),
            "lat_ms" => st.lat_ms = value.parse().unwrap_or(0.0),
            "buf" => st.buffer = value.to_string(),
            "peak_buf" => st.peak_buf = value.parse().unwrap_or(0),
            "underruns" => st.underruns = value.parse().unwrap_or(0),
            "ml" | "ml_active" => st.ml_active = bool_value(),
            "ml_prob" => st.ml_prob = value.parse().unwrap_or(0.0),
            "neural_vad" => st.neural_vad = bool_value(),
            "aec" => st.aec = bool_value(),
            "erle_db" => st.erle_db = value.parse().unwrap_or(0.0),
            "score" => st.score = value.parse().unwrap_or(0.0),
            "spectral" => st.spectral = value.parse().unwrap_or(0.0),
            "vad" => st.vad = value.parse().unwrap_or(0.0),
            "noise_dbfs" => st.noise_dbfs = value.parse().unwrap_or(0.0),
            "noise_gate" => st.noise_gate = value.parse().unwrap_or(0.0),
            "iso_gain" => st.iso_gain = value.parse().unwrap_or(0.0),
            "profile_gain" => st.profile_gain = value.parse().unwrap_or(0.0),
            "out_gain" => st.out_gain = value.parse().unwrap_or(0.0),
            "profile" => st.profile = value.to_string(),
            _ => {}
        }
    }
    if saw_any {
        Some(st)
    } else {
        None
    }
}

/// Parse a raw IPC line into a ControlMsg (used by the server and unit tests).
pub fn parse_command(line: &str) -> Option<ControlMsg> {
    let parts: Vec<&str> = line.trim().split_whitespace().collect();
    let head = parts.first()?.to_ascii_lowercase();
    let second = parts.get(1).map(|v| v.to_ascii_lowercase());
    let parse_bool = |v: &str| match v {
        "on" | "true" | "1" => Some(true),
        "off" | "false" | "0" => Some(false),
        _ => None,
    };
    let parse_num = |v: &str| v.parse::<f32>().ok().filter(|x| x.is_finite());
    match (head.as_str(), parts.len()) {
        ("me", 1) => Some(ControlMsg::LabelMe),
        ("not-me", 1) | ("not_me", 1) => Some(ControlMsg::LabelNotMe),
        ("label", 2) => match second.as_deref() {
            Some("me") => Some(ControlMsg::LabelMe),
            Some("not-me") | Some("not_me") => Some(ControlMsg::LabelNotMe),
            _ => None,
        },
        ("bypass", 1) | ("toggle", 1) => Some(ControlMsg::ToggleBypass),
        ("bypass", 2) => parse_bool(&parts[1].to_ascii_lowercase()).map(ControlMsg::SetBypass),
        ("reload", 1) | ("reload-settings", 1) | ("reload_settings", 1) => {
            Some(ControlMsg::ReloadSettings)
        }
        ("gain", 2) => parse_num(parts[1]).map(ControlMsg::SetGainDb),
        ("isolation", 2) => parse_num(parts[1]).map(ControlMsg::SetIsolation),
        ("auto-level", 2) | ("auto_level", 2) => {
            parse_bool(&parts[1].to_ascii_lowercase()).map(ControlMsg::SetAutoLevel)
        }
        ("presence", 2) => {
            parse_bool(&parts[1].to_ascii_lowercase()).map(ControlMsg::SetPresence)
        }
        ("presence-strength", 2) | ("presence_strength", 2) => {
            parse_num(parts[1]).map(ControlMsg::SetPresenceStrength)
        }
        ("noise-reset", 1) | ("noise_reset", 1) | ("reset-noise", 1) => {
            Some(ControlMsg::ResetNoiseFloor)
        }
        ("profile", 2) | ("use-profile", 2) | ("switch-profile", 2) => {
            if crate::profiles::validate_name(parts[1]).is_ok() {
                Some(ControlMsg::SwitchProfile(parts[1].to_string()))
            } else {
                None
            }
        }
        ("profile-save", 2) | ("save-profile", 2) => {
            if crate::profiles::validate_name(parts[1]).is_ok() {
                Some(ControlMsg::SaveProfile(parts[1].to_string()))
            } else {
                None
            }
        }
        ("quit", 1) | ("stop", 1) => Some(ControlMsg::Quit),
        _ => None,
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_PIPE_CONNECTED,
        ERROR_PIPE_LISTENING, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    };
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PeekNamedPipe, PIPE_NOWAIT, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, WaitNamedPipeW,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn current_user_sid() -> Option<String> {
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
            let mut buf = vec![0u8; needed.max(64) as usize];
            let ok = GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut needed,
            );
            CloseHandle(token);
            if ok == 0 {
                return None;
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut sid_str: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut sid_str) == 0 || sid_str.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *sid_str.add(len) != 0 && len < 256 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(sid_str, len));
            // The string is a one-time allocation; free with LocalFree if available.
            windows_sys::Win32::Foundation::LocalFree(sid_str as *mut c_void);
            Some(s)
        }
    }

    pub fn current_pipe_name() -> String {
        let sid = current_user_sid().unwrap_or_else(|| "user".to_string());
        pipe_name_for(&sid)
    }

    struct PipeAcl {
        _sd: *mut c_void,
        sa: SECURITY_ATTRIBUTES,
    }
    // SAFETY: the security descriptor is read-only after creation.
    unsafe impl Send for PipeAcl {}

    fn build_acl(sid: &str) -> Option<PipeAcl> {
        let sddl = pipe_security_sddl(sid);
        let sddl_w = wide(&sddl);
        let mut sd: *mut c_void = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                1, // SDDL_REVISION_1
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return None;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        Some(PipeAcl { _sd: sd, sa })
    }

    struct SendHandle(HANDLE);
    unsafe impl Send for SendHandle {}

    fn pipe_write(handle: HANDLE, text: &[u8]) -> Result<()> {
        let mut written_total = 0usize;
        let deadline = Instant::now() + Duration::from_secs(2);
        while written_total < text.len() && Instant::now() < deadline {
            let mut written = 0u32;
            let ok = unsafe {
                WriteFile(
                    handle,
                    text[written_total..].as_ptr(),
                    (text.len() - written_total) as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 && written > 0 {
                written_total += written as usize;
            } else {
                thread::sleep(Duration::from_millis(5));
            }
        }
        if written_total == text.len() {
            Ok(())
        } else {
            Err(anyhow!("named-pipe write timed out"))
        }
    }

    fn pipe_read_line(handle: HANDLE, timeout: Duration) -> Result<Option<String>> {
        let deadline = Instant::now() + timeout;
        let mut buf: Vec<u8> = Vec::new();
        while Instant::now() < deadline {
            let mut avail = 0u32;
            let ok = unsafe {
                PeekNamedPipe(handle, std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut avail, std::ptr::null_mut())
            };
            if ok == 0 {
                return Ok(None);
            }
            if avail > 0 {
                let mut tmp = [0u8; 512];
                let want = (avail as usize).min(tmp.len());
                let mut read = 0u32;
                let ok = unsafe {
                    ReadFile(handle, tmp.as_mut_ptr(), want as u32, &mut read, std::ptr::null_mut())
                };
                if ok == 0 || read == 0 {
                    return Ok(None);
                }
                buf.extend_from_slice(&tmp[..read as usize]);
                if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                    return Ok(Some(String::from_utf8_lossy(&buf[..pos]).to_string()));
                }
            } else {
                thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(None)
    }

    fn handle_pipe_conn(
        handle: HANDLE,
        state: &Arc<SharedState>,
        tx: &Sender<ControlMsg>,
        processor: &Arc<Mutex<Processor>>,
        token: &str,
    ) {
        let auth = pipe_read_line(handle, AUTH_TIMEOUT).ok().flatten();
        let Some(auth) = auth else {
            unsafe { CloseHandle(handle) };
            return;
        };
        let mut lines = vec![auth];
        let responses = handle_lines(&lines, token, state, tx, processor);
        if responses.first().map(|s| s.as_str()) != Some("ok") {
            let _ = pipe_write(handle, b"auth failed\n");
            unsafe { CloseHandle(handle) };
            return;
        }
        if pipe_write(handle, b"ok\n").is_err() {
            unsafe { CloseHandle(handle) };
            return;
        }
        if let Ok(Some(cmd)) = pipe_read_line(handle, AUTH_TIMEOUT) {
            lines.push(cmd);
            let responses = handle_lines(&lines, token, state, tx, processor);
            if let Some(resp) = responses.get(1) {
                let _ = pipe_write(handle, format!("{}\n", resp).as_bytes());
            }
        }
        unsafe { CloseHandle(handle) };
    }

    pub fn start_pipe_server(
        state: Arc<SharedState>,
        tx: Sender<ControlMsg>,
        processor: Arc<Mutex<Processor>>,
        token_path: PathBuf,
    ) -> Result<Option<thread::JoinHandle<()>>> {
        let sid = current_user_sid().ok_or_else(|| anyhow!("could not resolve current user SID"))?;
        let acl = build_acl(&sid).ok_or_else(|| anyhow!("could not build user-only pipe DACL"))?;
        let name = pipe_name_for(&sid);
        let name_w = wide(&name);
        // Probe that we can create an instance before writing a token/starting.
        let probe = unsafe {
            CreateNamedPipeW(
                name_w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT,
                PIPE_UNLIMITED_INSTANCES,
                4096,
                4096,
                0,
                &acl.sa,
            )
        };
        if probe == INVALID_HANDLE_VALUE {
            return Err(anyhow!("CreateNamedPipeW failed: {}", unsafe { GetLastError() }));
        }
        unsafe { CloseHandle(probe) };
        let token = generate_token(&token_path)?;
        state.ipc_enabled.store(true, Ordering::SeqCst);
        let spawn_state = state.clone();
        let thread_token_path = token_path.clone();
        let handle = thread::Builder::new()
            .name("mu-ipc".into())
            .spawn(move || {
                let acl = acl;
                while spawn_state.running.load(Ordering::SeqCst)
                    && spawn_state.ipc_enabled.load(Ordering::SeqCst)
                {
                    let pipe = unsafe {
                        CreateNamedPipeW(
                            name_w.as_ptr(),
                            PIPE_ACCESS_DUPLEX,
                            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT,
                            PIPE_UNLIMITED_INSTANCES,
                            4096,
                            4096,
                            0,
                            &acl.sa,
                        )
                    };
                    if pipe == INVALID_HANDLE_VALUE {
                        eprintln!(
                            "[Microphone Utilities] named-pipe instance failed: {}",
                            unsafe { GetLastError() }
                        );
                        thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                    // Wait for a client on this instance, checking shutdown state.
                    let mut connected = false;
                    while spawn_state.running.load(Ordering::SeqCst)
                        && spawn_state.ipc_enabled.load(Ordering::SeqCst)
                    {
                        let ok = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) };
                        let err = if ok == 0 { unsafe { GetLastError() } } else { 0 };
                        if ok != 0 || err == ERROR_PIPE_CONNECTED {
                            connected = true;
                            break;
                        }
                        if err != ERROR_PIPE_LISTENING && err != 232 /* ERROR_NO_DATA */ {
                            break;
                        }
                        thread::sleep(Duration::from_millis(25));
                    }
                    if !connected {
                        unsafe { CloseHandle(pipe) };
                        break;
                    }
                    let conn_state = spawn_state.clone();
                    let conn_tx = tx.clone();
                    let conn_processor = processor.clone();
                    let conn_token = token.clone();
                    let h = SendHandle(pipe);
                    if let Err(e) = thread::Builder::new()
                        .name("mu-ipc-conn".into())
                        .spawn(move || {
                            let h = h;
                            handle_pipe_conn(h.0, &conn_state, &conn_tx, &conn_processor, &conn_token)
                        })
                    {
                        eprintln!("[Microphone Utilities] failed to spawn IPC pipe worker: {}", e);
                        unsafe { CloseHandle(pipe) };
                    }
                }
                let _ = std::fs::remove_file(&thread_token_path);
            })
            .context("failed to spawn named-pipe IPC thread")?;
        Ok(Some(handle))
    }

    pub fn pipe_request(token: &str, command: &str) -> Result<String> {
        let name = current_pipe_name();
        let name_w = wide(&name);
        let deadline = Instant::now() + Duration::from_millis(1500);
        let mut handle: HANDLE = INVALID_HANDLE_VALUE;
        while Instant::now() < deadline {
            handle = unsafe {
                CreateFileW(
                    name_w.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                break;
            }
            let err = unsafe { GetLastError() };
            // No pipe exists: the processor may be using the TCP fallback. Do
            // not wait out the whole timeout before trying 127.0.0.1.
            if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
                break;
            }
            unsafe {
                WaitNamedPipeW(name_w.as_ptr(), 100);
            }
            thread::sleep(Duration::from_millis(20));
        }
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return Err(anyhow!("could not open {}", name));
        }
        pipe_write(handle, format!("auth {}\n", token).as_bytes())?;
        let auth_reply = pipe_read_line(handle, AUTH_TIMEOUT)?
            .ok_or_else(|| anyhow!("IPC server closed the connection during authentication"))?;
        if auth_reply.trim() != "ok" {
            unsafe { CloseHandle(handle) };
            return Err(anyhow!("IPC authentication failed: {}", auth_reply.trim()));
        }
        pipe_write(handle, format!("{}\n", command).as_bytes())?;
        let reply = pipe_read_line(handle, AUTH_TIMEOUT)?
            .ok_or_else(|| anyhow!("IPC server closed the connection without a response"))?;
        unsafe { CloseHandle(handle) };
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_control_commands() {
        assert!(matches!(parse_command("me"), Some(ControlMsg::LabelMe)));
        assert!(matches!(parse_command("LABEL not-me"), Some(ControlMsg::LabelNotMe)));
        assert!(matches!(parse_command("bypass"), Some(ControlMsg::ToggleBypass)));
        assert!(matches!(parse_command("bypass on"), Some(ControlMsg::SetBypass(true))));
        assert!(matches!(parse_command("BYPASS off"), Some(ControlMsg::SetBypass(false))));
        assert_eq!(parse_command("bypass maybe"), None);
        assert!(matches!(parse_command("reload"), Some(ControlMsg::ReloadSettings)));
        assert!(matches!(parse_command("reload-settings"), Some(ControlMsg::ReloadSettings)));
        assert!(matches!(parse_command("gain -12.5"), Some(ControlMsg::SetGainDb(v)) if v == -12.5));
        assert!(matches!(parse_command("isolation 0.5"), Some(ControlMsg::SetIsolation(v)) if v == 0.5));
        assert!(matches!(parse_command("auto-level off"), Some(ControlMsg::SetAutoLevel(false))));
        assert!(matches!(parse_command("presence on"), Some(ControlMsg::SetPresence(true))));
        assert!(matches!(parse_command("presence-strength 0.4"), Some(ControlMsg::SetPresenceStrength(v)) if v == 0.4));
        assert!(matches!(parse_command("noise-reset"), Some(ControlMsg::ResetNoiseFloor)));
        assert!(matches!(parse_command("profile office"), Some(ControlMsg::SwitchProfile(name)) if name == "office"));
        assert!(matches!(parse_command("PROFILE Office"), Some(ControlMsg::SwitchProfile(name)) if name == "Office"));
        assert!(matches!(parse_command("profile-save Desk-2"), Some(ControlMsg::SaveProfile(name)) if name == "Desk-2"));
        assert!(matches!(parse_command("LABEL NOT-ME"), Some(ControlMsg::LabelNotMe)));
        assert!(matches!(parse_command("profile-save desk"), Some(ControlMsg::SaveProfile(name)) if name == "desk"));
        assert_eq!(parse_command("profile ../bad"), None);
        assert_eq!(parse_command("profile-save ../bad"), None);
        assert_eq!(parse_command("nonsense"), None);
        assert_eq!(parse_command("gain nan"), None);
        assert_eq!(parse_command("isolation inf"), None);
    }

    #[test]
    fn finish_response_treats_error_prefix_as_failure() {
        assert!(finish_response("profile use", "ok".to_string()).is_ok());
        assert!(finish_response("profile use", "error: unknown profile 'nosuch'".to_string()).is_err());
        assert!(finish_response("status", "unknown command".to_string()).is_err());
    }

    #[test]
    fn parses_status_response_line() {
        let line = "bypass=false voice_prob=0.87 rms_dbfs=-21.5 gain_db=6.0 target_dbfs=-16.0 auto_level=true isolation=0.92 presence=true frames=589 dsp_us=25.0 lat_ms=52 buf=2656/96000 peak_buf=2740 underruns=1";
        let st = parse_status_line(line).unwrap();
        assert!(!st.bypass);
        assert!((st.voice_prob - 0.87).abs() < 1e-6);
        assert!((st.gain_db - 6.0).abs() < 1e-6);
        assert!(st.auto_level);
        assert!(st.presence);
        assert_eq!(st.frames, 589);
        assert_eq!(st.buffer, "2656/96000");
        assert_eq!(st.peak_buf, 2740);
        assert_eq!(st.underruns, 1);
        assert!(parse_status_line("ok").is_none());
        assert!(parse_status_line("").is_none());

        let rich = "bypass=false voice_prob=0.5 rms_dbfs=-20 pitch=142 gain_db=0 target_dbfs=-16 auto_level=true isolation=0.9 presence=true frames=1 dsp_us=10 lat_ms=40 buf=1/2 peak_buf=2 underruns=0 ml=true ml_prob=0.77 neural_vad=true aec=true erle_db=12.5 score=0.81 spectral=0.88 vad=0.93 noise_dbfs=-41.0 noise_gate=0.94 iso_gain=0.77 profile_gain=0.96 out_gain=0.70 profile=office";
        let st = parse_status_line(rich).unwrap();
        assert_eq!(st.pitch_hz, 142.0);
        assert!(st.ml_active && st.neural_vad && st.aec);
        assert!((st.ml_prob - 0.77).abs() < 1e-6);
        assert!((st.erle_db - 12.5).abs() < 1e-6);
        assert!((st.score - 0.81).abs() < 1e-6);
        assert!((st.spectral - 0.88).abs() < 1e-6);
        assert!((st.vad - 0.93).abs() < 1e-6);
        assert!((st.noise_dbfs + 41.0).abs() < 1e-6);
        assert!((st.iso_gain - 0.77).abs() < 1e-6);
        assert!((st.profile_gain - 0.96).abs() < 1e-6);
        assert!((st.out_gain - 0.70).abs() < 1e-6);
        assert_eq!(st.profile, "office");
    }

    #[test]
    fn token_writes_and_loads() {
        let dir = std::env::temp_dir().join(format!("mu_ipc_{}", std::process::id()));
        let path = dir.join("ipc.token");
        write_token_file(&path, "deadbeef").unwrap();
        assert_eq!(load_token(None, &path).unwrap(), "deadbeef");
        assert_eq!(load_token(Some(" override "), &path).unwrap(), "override");
        assert!(constant_time_eq("deadbeef", "deadbeef"));
        assert!(!constant_time_eq("deadbeef", "deadbee0"));
        assert!(!constant_time_eq("deadbeef", "deadbe"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pipe_name_and_dacl_are_user_scoped() {
        let sid = "S-1-5-21-1234567890-123456789-123456789-1001";
        let name = pipe_name_for(sid);
        assert!(name.starts_with("\\\\.\\pipe\\MicrophoneUtilities-"));
        assert!(name.ends_with(sid));
        let sddl = pipe_security_sddl(sid);
        assert_eq!(sddl, format!("D:P(A;;GA;;;{sid})"));
        // SID strings with unusual characters are reduced to a safe pipe suffix.
        let odd = pipe_name_for("S-1-5\\bad name");
        assert!(!odd.contains(' ') && odd.contains("S-1-5badname"));
    }

    #[test]
    fn extended_ipc_commands_respond_and_parse_bypass_modes() {
        let dir = std::env::temp_dir().join(format!("mu_ipc_ext_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let profile = dir.join("profile.toml");
        let state = SharedState::new(profile);
        let (tx, rx) = crossbeam_channel::bounded(8);
        let processor = Arc::new(Mutex::new(Processor::new(
            crate::config::Config::default(),
            crate::profile::VoiceProfile::default(),
        )));
        let token = "secret";
        let ask = |line: &str| {
            let lines = vec!["auth secret".to_string(), line.to_string()];
            handle_lines(&lines, token, &state, &tx, &processor)
                .get(1)
                .cloned()
                .unwrap_or_default()
        };
        assert!(ask("ping").starts_with("pong version="));
        assert!(ask("version").starts_with("version="));
        let latency = ask("latency");
        assert!(latency.starts_with("latency fft="), "got {latency}");
        assert!(latency.contains("hop="));
        assert!(latency.contains("lookahead_ms="));
        assert!(ask("features-list").starts_with("features="));
        let help = ask("help");
        assert!(help.contains("reload") && help.contains("ping"));
        assert_eq!(ask("reload"), "ok");
        assert_eq!(ask("bypass on"), "ok");
        let mut got = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            got.push(msg);
        }
        assert!(got.iter().any(|m| matches!(m, ControlMsg::ReloadSettings)));
        assert!(got.iter().any(|m| matches!(m, ControlMsg::SetBypass(true))));
        // Unauthenticated requests are rejected before any command runs.
        let bad = handle_lines(
            &["auth wrong".to_string(), "ping".to_string()],
            token,
            &state,
            &tx,
            &processor,
        );
        assert_eq!(bad, vec!["auth failed".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn response_errors_are_clear() {
        assert!(finish_response("me", "ok".into()).is_ok());
        assert!(finish_response("x", "unknown command (try: me)".into()).is_err());
        assert!(finish_response("x", "auth failed".into()).is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn stop_processor_writes_stop_request_without_windows_mutex() {
        let dir = std::env::temp_dir().join(format!("mu_ipc_stop_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let profile = dir.join("profile.toml");
        stop_processor(&profile, Duration::from_millis(10)).unwrap();
        assert!(crate::instance::stop_requested(&profile));
        crate::instance::clear_stop_request(&profile);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
