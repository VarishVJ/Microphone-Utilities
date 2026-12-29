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
use std::time::Duration;

/// Localhost-only control port for `microphone-utilities send <command>`.
pub const IPC_PORT: u16 = 47891;
const AUTH_TIMEOUT: Duration = Duration::from_secs(2);

pub fn start_server(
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
    // Generate a per-run random token and store it in the user's config directory.
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{:02x}", b)).collect();
    if let Err(e) = write_token_file(&token_path, &token) {
        let _ = std::fs::remove_file(&token_path);
        return Err(e);
    }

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
                        // Handle each connection on its own thread so a slow or
                        // idle client (within the 2 s auth timeout) cannot stall
                        // accept/quit/status traffic.
                        let conn_state = spawn_state.clone();
                        let conn_tx = tx.clone();
                        let conn_processor = processor.clone();
                        let conn_token = token.clone();
                        if let Err(e) = thread::Builder::new()
                            .name("mu-ipc-conn".into())
                            .spawn(move || {
                                if let Err(e) = handle_connection(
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

fn write_token_file(path: &Path, token: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, token).with_context(|| format!("failed to write IPC token {}", path.display()))?;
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

fn handle_connection(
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

    let mut auth_line = String::new();
    reader.read_line(&mut auth_line)?;
    let auth = auth_line.trim();
    let provided = auth.strip_prefix("auth ").unwrap_or("");
    if !constant_time_eq(provided, token) {
        writeln!(out, "auth failed")?;
        return Ok(());
    }
    writeln!(out, "ok")?;

    let mut line = String::new();
    reader.read_line(&mut line)?;
    let cmd = line.trim().to_lowercase();
    if !cmd.is_empty() {
        state.ipc_used.store(true, Ordering::SeqCst);
    }

    let response = if cmd == "status" || cmd == "stats" {
        let p = processor.lock();
        let t = &state.telemetry;
        format!(
            "bypass={} voice_prob={:.2} rms_dbfs={:.1} gain_db={:.1} target_dbfs={:.1} auto_level={} isolation={:.2} presence={} frames={} dsp_us={:.1} lat_ms={:.0} buf={}/{} peak_buf={} underruns={}",
            state.bypass.load(Ordering::SeqCst),
            p.last_voice_prob,
            p.last_rms_dbfs,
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
    } else if let Some(msg) = parse_command(&cmd) {
        tx.send(msg)?;
        "ok".into()
    } else {
        "unknown command (try: me, not-me, bypass, gain N, isolation N, auto-level on|off, presence on|off, presence-strength N, noise-reset, noise-status, status, quit)".into()
    };
    writeln!(out, "{}", response)?;
    Ok(())
}

/// Send one command to a running processor and return its response line
/// without printing it (used by the native app's live status/control panel).
pub fn request_command(args: &[String], token_path: &Path, token_override: Option<&str>) -> Result<String> {
    if args.is_empty() {
        return Err(anyhow!(
            "usage: microphone-utilities send <me|not-me|bypass|gain N|isolation N|auto-level on|off|presence on|off|presence-strength N|noise-reset|noise-status|status|quit>"
        ));
    }
    let token = load_token(token_override, token_path)?;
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
    let command = args.join(" ");
    writeln!(stream, "{}", command)?;
    response.clear();
    if reader.read_line(&mut response)? == 0 {
        return Err(anyhow!("IPC server closed the connection without a response"));
    }
    let line = response.trim();
    if line.starts_with("unknown command") || line.starts_with("auth failed") {
        return Err(anyhow!("IPC command '{}' failed: {}", command, line));
    }
    Ok(line.to_string())
}

pub fn send_command(args: &[String], token_path: &Path, token_override: Option<&str>) -> Result<()> {
    let line = request_command(args, token_path, token_override)?;
    println!("{}", line);
    Ok(())
}

/// Parsed fields of the `status` IPC response, shown in the native app.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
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
}

/// Parse one `status` response line (`key=value` pairs). Returns `None` when the
/// line is not a status response.
#[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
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
    let lowered = line.trim().to_lowercase();
    let parts: Vec<&str> = lowered.split_whitespace().collect();
    let parse_bool = |v: &str| match v {
        "on" | "true" | "1" => Some(true),
        "off" | "false" | "0" => Some(false),
        _ => None,
    };
    let parse_num = |v: &str| v.parse::<f32>().ok().filter(|x| x.is_finite());
    match parts.as_slice() {
        ["me"] | ["label", "me"] => Some(ControlMsg::LabelMe),
        ["not-me"] | ["not_me"] | ["label", "not-me"] | ["label", "not_me"] => Some(ControlMsg::LabelNotMe),
        ["bypass"] | ["toggle"] => Some(ControlMsg::ToggleBypass),
        ["gain", v] => parse_num(v).map(ControlMsg::SetGainDb),
        ["isolation", v] => parse_num(v).map(ControlMsg::SetIsolation),
        ["auto-level", v] | ["auto_level", v] => parse_bool(v).map(ControlMsg::SetAutoLevel),
        ["presence", v] => parse_bool(v).map(ControlMsg::SetPresence),
        ["presence-strength", v] | ["presence_strength", v] => parse_num(v).map(ControlMsg::SetPresenceStrength),
        ["noise-reset"] | ["noise_reset"] | ["reset-noise"] => Some(ControlMsg::ResetNoiseFloor),
        ["quit"] | ["stop"] => Some(ControlMsg::Quit),
        _ => None,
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
        assert!(matches!(parse_command("gain -12.5"), Some(ControlMsg::SetGainDb(v)) if v == -12.5));
        assert!(matches!(parse_command("isolation 0.5"), Some(ControlMsg::SetIsolation(v)) if v == 0.5));
        assert!(matches!(parse_command("auto-level off"), Some(ControlMsg::SetAutoLevel(false))));
        assert!(matches!(parse_command("presence on"), Some(ControlMsg::SetPresence(true))));
        assert!(matches!(parse_command("presence-strength 0.4"), Some(ControlMsg::SetPresenceStrength(v)) if v == 0.4));
        assert!(matches!(parse_command("noise-reset"), Some(ControlMsg::ResetNoiseFloor)));
        assert_eq!(parse_command("nonsense"), None);
        assert_eq!(parse_command("gain nan"), None);
        assert_eq!(parse_command("isolation inf"), None);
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
}
