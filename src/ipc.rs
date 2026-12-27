use crate::dsp::Processor;
use crate::{ControlMsg, SharedState};
use anyhow::{anyhow, Context, Result};
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Localhost-only control port for `microphone-utilities send <command>`.
pub const IPC_PORT: u16 = 47891;

pub fn start_server(
    state: Arc<SharedState>,
    tx: Sender<ControlMsg>,
    processor: Arc<Mutex<Processor>>,
) -> Result<()> {
    let listener = match TcpListener::bind(("127.0.0.1", IPC_PORT)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[Microphone Utilities] IPC disabled (port {} unavailable: {})", IPC_PORT, e);
            return Ok(());
        }
    };
    thread::Builder::new()
        .name("mu-ipc".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if !state.running.load(Ordering::SeqCst) {
                    break;
                }
                match stream {
                    Ok(s) => {
                        let _ = handle_connection(s, &state, &tx, &processor);
                    }
                    Err(e) => eprintln!("[Microphone Utilities] IPC accept error: {}", e),
                }
            }
        })
        .context("failed to spawn IPC thread")?;
    Ok(())
}

fn handle_connection(
    stream: TcpStream,
    state: &Arc<SharedState>,
    tx: &Sender<ControlMsg>,
    processor: &Arc<Mutex<Processor>>,
) -> Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let cmd = line.trim().to_lowercase();

    let response = if cmd == "status" || cmd == "stats" {
        let p = processor.lock();
        format!(
            "bypass={} voice_prob={:.2} rms_dbfs={:.1} gain_db={:.1} target_dbfs={:.1} auto_level={} isolation={:.2} presence={} frames={} dsp_us={:.1}",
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
        )
    } else if let Some(msg) = parse_command(&cmd) {
        tx.send(msg)?;
        "ok".into()
    } else {
        "unknown command (try: me, not-me, bypass, gain N, isolation N, auto-level on|off, presence on|off, status, quit)".into()
    };
    let mut out = stream.try_clone()?;
    writeln!(out, "{}", response)?;
    Ok(())
}

pub fn send_command(args: &[String]) -> Result<()> {
    if args.is_empty() {
        return Err(anyhow!(
            "usage: microphone-utilities send <me|not-me|bypass|gain N|isolation N|auto-level on|off|presence on|off|status|quit>"
        ));
    }
    let mut stream = TcpStream::connect(("127.0.0.1", IPC_PORT))
        .with_context(|| format!("could not connect to running Microphone Utilities on 127.0.0.1:{}", IPC_PORT))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    writeln!(stream, "{}", args.join(" "))?;
    let mut response = String::new();
    BufReader::new(stream).read_line(&mut response)?;
    print!("{}", response.trim_end());
    println!();
    Ok(())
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
    match parts.as_slice() {
        ["me"] | ["label", "me"] => Some(ControlMsg::LabelMe),
        ["not-me"] | ["not_me"] | ["label", "not-me"] | ["label", "not_me"] => Some(ControlMsg::LabelNotMe),
        ["bypass"] | ["toggle"] => Some(ControlMsg::ToggleBypass),
        ["gain", v] => v.parse::<f32>().ok().map(ControlMsg::SetGainDb),
        ["isolation", v] => v.parse::<f32>().ok().map(ControlMsg::SetIsolation),
        ["auto-level", v] | ["auto_level", v] => parse_bool(v).map(ControlMsg::SetAutoLevel),
        ["presence", v] => parse_bool(v).map(ControlMsg::SetPresence),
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
        assert_eq!(parse_command("nonsense"), None);
    }
}
