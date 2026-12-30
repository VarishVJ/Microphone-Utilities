//! Local, token-protected Feature Manager web UI.
//!
//! The UI is a single embedded HTML page served on an ephemeral localhost port
//! and opened in the user's browser. All state changes go through the same
//! `features` module helpers used by the CLI so the installer, post-install
//! uninstalls, recommendations, and their settings behave identically.

use crate::config::{self, Config};
use crate::features;
use crate::update;
use anyhow::{anyhow, Context, Result};
use rand::RngCore;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

const INDEX_HTML: &str = include_str!("../assets/feature_manager.html");
const MAX_REQUEST_BYTES: usize = 64 * 1024;

pub struct FeatureUiServer {
    url: String,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FeatureUiServer {
    /// Start serving the Feature Manager on a random localhost port. `mode` is
    /// `"install"` (show the installation feature picker) or `"manage"`.
    pub fn start(profile_path: PathBuf, mode: &'static str) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .context("failed to bind Feature Manager UI on localhost")?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let mut bytes = [0u8; 24];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        let token: String = bytes.iter().map(|b| format!("{:02x}", b)).collect();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let thread_token = token.clone();
        let url = format!("http://127.0.0.1:{}/?token={}&mode={}", port, token, mode);
        let handle = thread::Builder::new()
            .name("mu-feature-ui".into())
            .spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = handle_request(stream, &profile_path, &thread_token, mode);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(30));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(50)),
                    }
                }
            })
            .context("failed to spawn Feature Manager UI thread")?;
        Ok(Self {
            url,
            stop,
            handle: Some(handle),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Open the UI in the system default browser; returns false if launching
    /// failed (the caller should print the URL instead).
    pub fn open_browser(&self) -> bool {
        open_url(&self.url)
    }
}

impl Drop for FeatureUiServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn open_url(url: &str) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Launch via cmd's raw argument string so the URL's `?`/`&` query
        // characters are not re-parsed or stripped by intermediate quoting.
        let mut cmd = std::process::Command::new("cmd");
        cmd.raw_arg(format!("/C start \"\" \"{}\"", url.replace('"', "%22")));
        cmd.creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| true)
            .unwrap_or(false)
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| true)
            .unwrap_or(false)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| true)
            .unwrap_or(false)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = url;
        false
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(v);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_pairs(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in input.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn parse_id_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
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

fn json_result(ok: bool, message: &str) -> String {
    format!(
        "{{\"ok\":{},\"message\":\"{}\"}}",
        if ok { "true" } else { "false" },
        json_escape(message)
    )
}

fn respond(stream: &mut TcpStream, status: u16, reason: &str, content_type: &str, body: &str) -> std::io::Result<()> {
    let bytes = body.as_bytes();
    write!(
        stream,
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        status,
        reason,
        content_type,
        bytes.len()
    )?;
    stream.write_all(bytes)?;
    stream.flush()
}

fn read_request(stream: &mut TcpStream) -> Result<(String, String, HashMap<String, String>, Vec<u8>)> {
    stream.set_nonblocking(false).ok();
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(2))).ok();
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).context("failed to read request")?;
        if n == 0 {
            return Err(anyhow!("connection closed before headers"));
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > MAX_REQUEST_BYTES {
            return Err(anyhow!("request too large"));
        }
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos;
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().ok_or_else(|| anyhow!("missing request line"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let target = parts.next().unwrap_or("").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0)
        .min(MAX_REQUEST_BYTES);
    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).context("failed to read request body")?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
        if body.len() > MAX_REQUEST_BYTES {
            return Err(anyhow!("request body too large"));
        }
    }
    body.truncate(content_len);
    Ok((method, target, headers, body))
}

fn handle_request(
    mut stream: TcpStream,
    profile_path: &std::path::Path,
    token: &str,
    mode: &str,
) -> Result<()> {
    let (method, target, headers, body) = match read_request(&mut stream) {
        Ok(v) => v,
        Err(e) => {
            let _ = respond(
                &mut stream,
                400,
                "Bad Request",
                "application/json",
                &json_result(false, &format!("{e:#}")),
            );
            return Ok(());
        }
    };
    let (path, query_str) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let query = parse_pairs(query_str);
    let header_token = headers.get("x-mu-token").map(String::as_str);
    let query_token = query.get("token").map(String::as_str);
    let authorized = header_token == Some(token) || query_token == Some(token);

    match (method.as_str(), path) {
        ("GET", "/") | ("GET", "/index.html") => {
            if query_token != Some(token) {
                let _ = respond(
                    &mut stream,
                    403,
                    "Forbidden",
                    "text/plain; charset=utf-8",
                    "Open the Feature Manager using the URL printed by `microphone-utilities features manage`.",
                );
            } else {
                let _ = respond(&mut stream, 200, "OK", "text/html; charset=utf-8", INDEX_HTML);
            }
        }
        ("GET", "/api/state") => {
            if !authorized {
                let _ = respond(
                    &mut stream,
                    403,
                    "Forbidden",
                    "application/json",
                    &json_result(false, "missing or invalid token"),
                );
                return Ok(());
            }
            let now = features::now_unix();
            match features::state_json(profile_path, mode, now) {
                Ok(json) => {
                    let _ = respond(&mut stream, 200, "OK", "application/json", &json);
                }
                Err(e) => {
                    let _ = respond(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        "application/json",
                        &json_result(false, &format!("{e:#}")),
                    );
                }
            }
        }
        ("GET", "/api/update") => {
            if !authorized {
                let _ = respond(
                    &mut stream,
                    403,
                    "Forbidden",
                    "application/json",
                    &json_result(false, "missing or invalid token"),
                );
                return Ok(());
            }
            let installed = crate::features::FeatureState::load_or_default(
                profile_path,
                crate::features::now_unix(),
            )
            .map(|s| s.is_installed("auto-update"))
            .unwrap_or(false);
            let base = update::state_json(profile_path);
            let json = format!(
                "{},\"update_feature_installed\":{}}}",
                base.trim_end_matches('}'),
                installed
            );
            let _ = respond(&mut stream, 200, "OK", "application/json", &json);
        }
        ("POST", "/api/action") => {
            if !authorized {
                let _ = respond(
                    &mut stream,
                    403,
                    "Forbidden",
                    "application/json",
                    &json_result(false, "missing or invalid token"),
                );
                return Ok(());
            }
            let body_str = String::from_utf8_lossy(&body);
            let form = parse_pairs(&body_str);
            let now = features::now_unix();
            let result = dispatch_action(profile_path, &form, now);
            match result {
                Ok(msg) => {
                    let _ = respond(
                        &mut stream,
                        200,
                        "OK",
                        "application/json",
                        &json_result(true, &msg),
                    );
                }
                Err(e) => {
                    let _ = respond(
                        &mut stream,
                        400,
                        "Bad Request",
                        "application/json",
                        &json_result(false, &format!("{e:#}")),
                    );
                }
            }
        }
        _ => {
            let _ = respond(
                &mut stream,
                404,
                "Not Found",
                "application/json",
                &json_result(false, "not found"),
            );
        }
    }
    Ok(())
}

fn dispatch_action(
    profile_path: &std::path::Path,
    form: &HashMap<String, String>,
    now: u64,
) -> Result<String> {
    match form.get("action").map(String::as_str).unwrap_or("") {
        "install" => {
            let ids = parse_id_list(form.get("features").map(String::as_str).unwrap_or(""));
            if ids.is_empty() {
                return Err(anyhow!("no features selected"));
            }
            features::install_features(profile_path, &ids, now)
        }
        "uninstall" => {
            let ids = parse_id_list(form.get("features").map(String::as_str).unwrap_or(""));
            if ids.is_empty() {
                return Err(anyhow!("no features selected"));
            }
            features::uninstall_features(profile_path, &ids, now)
        }
        "set_installed" => {
            let ids = parse_id_list(form.get("features").map(String::as_str).unwrap_or(""));
            if ids.is_empty() {
                return Err(anyhow!("no features selected"));
            }
            features::set_installed_features(profile_path, &ids, now)
        }
        "recommendations" => {
            let enabled = form.get("enabled").map(|v| matches!(v.as_str(), "true" | "1" | "on"));
            let inactive_days = match form.get("inactive_days") {
                Some(v) => Some(
                    v.trim()
                        .parse::<u32>()
                        .map_err(|_| anyhow!("inactive_days must be a whole number"))?,
                ),
                None => None,
            };
            let never = form
                .get("never_recommend")
                .map(|v| parse_id_list(v));
            let reset_usage = form
                .get("reset_usage")
                .map(|v| matches!(v.as_str(), "true" | "1" | "on"))
                .unwrap_or(false);
            features::update_recommendation_settings(
                profile_path,
                enabled,
                inactive_days,
                never,
                reset_usage,
                now,
            )
        }
        "update_check" => {
            features::require_installed(profile_path, "auto-update")?;
            let msg = update::request_check(profile_path)?;
            features::mark_features_used(profile_path, &["auto-update"], now)?;
            Ok(msg)
        }
        "update_settings" => {
            features::require_installed(profile_path, "auto-update")?;
            let auto = form
                .get("auto_update")
                .map(|v| matches!(v.as_str(), "true" | "1" | "on"));
            let mode_raw = form.get("update_mode").map(String::as_str);
            let mode = mode_raw.and_then(update::UpdateMode::parse);
            if mode_raw.is_some() && mode.is_none() {
                return Err(anyhow!(
                    "update_mode must be immediate, background, on-exit, or next-launch"
                ));
            }
            let settings = config::settings_path(profile_path);
            let mut cfg = Config::load(&settings)?;
            if let Some(auto) = auto {
                cfg.auto_update = auto;
            }
            if let Some(mode) = mode {
                cfg.update_mode = mode.as_str().to_string();
            }
            cfg.sanitize();
            cfg.save(&settings)?;
            features::mark_features_used(profile_path, &["auto-update"], now)?;
            Ok(format!(
                "Update settings saved: automatic checks {}; install timing '{}'",
                if cfg.auto_update { "on" } else { "off" },
                cfg.update_mode
            ))
        }
        other => Err(anyhow!("unknown action '{}'", other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::SocketAddr;

    fn start_test_server(tag: &str) -> (FeatureUiServer, PathBuf, String, SocketAddr, String) {
        let dir = std::env::temp_dir().join(format!("mu_feature_ui_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let profile = dir.join("profile.toml");
        // Seed a small installed set without `autostart` so UI actions in tests
        // never touch the real HKCU Run auto-start entry.
        let mut seed = features::FeatureState::default();
        seed.installed = vec![
            "voice-isolation".to_string(),
            "auto-level".to_string(),
            "stereo-presence".to_string(),
        ];
        seed.save(&profile).unwrap();
        let server = FeatureUiServer::start(profile.clone(), "manage").unwrap();
        let url = server.url().to_string();
        let rest = url.strip_prefix("http://").unwrap();
        let (hostport, query) = rest.split_once("/?").unwrap();
        let token = query
            .split('&')
            .find_map(|p| p.strip_prefix("token="))
            .unwrap()
            .to_string();
        let addr: SocketAddr = hostport.parse().unwrap();
        (server, profile, token, addr, url)
    }

    fn request(addr: SocketAddr, method: &str, path: &str, token: Option<&str>, body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(addr).unwrap();
        let mut req = format!("{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n", method, path, addr);
        if let Some(t) = token {
            req.push_str(&format!("X-MU-Token: {}\r\n", t));
        }
        if !body.is_empty() {
            req.push_str(&format!(
                "Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        req.push_str("\r\n");
        req.push_str(body);
        stream.write_all(req.as_bytes()).unwrap();
        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        reader.read_line(&mut status_line).unwrap();
        let status: u16 = status_line.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0);
        // Consume headers
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" || line == "\n" {
                break;
            }
        }
        let mut body = String::new();
        let _ = reader.read_to_string(&mut body);
        (status, body)
    }

    #[test]
    fn serves_ui_and_state_behind_token_and_applies_actions() {
        let (server, profile, token, addr, url) = start_test_server("api");
        assert!(url.contains("mode=manage"));

        // Page requires the token query parameter.
        let (status, _) = request(addr, "GET", "/", None, "");
        assert_eq!(status, 403);
        let (status, body) = request(addr, "GET", &format!("/?token={}", token), None, "");
        assert_eq!(status, 200);
        assert!(body.contains("Feature Manager"));
        assert!(body.contains("Turn off these recommendations"));
        assert!(body.contains("Check for updates"));

        // State API requires the token header.
        let (status, _) = request(addr, "GET", "/api/state", None, "");
        assert_eq!(status, 403);
        let (status, body) = request(addr, "GET", "/api/state", Some(&token), "");
        assert_eq!(status, 200);
        assert!(body.contains("\"mode\":\"manage\""));
        assert!(body.contains("\"id\":\"voice-isolation\""));

        // Update status endpoint requires the token and reports the four timings.
        let (status, _) = request(addr, "GET", "/api/update", None, "");
        assert_eq!(status, 403);
        let (status, body) = request(addr, "GET", "/api/update", Some(&token), "");
        assert_eq!(status, 200);
        assert!(body.contains("\"current_version\""));
        assert!(body.contains("\"update_mode\""));
        assert!(body.contains("\"on-exit\""));

        // Installer-style set_installed keeps only voice-isolation.
        let (status, body) = request(
            addr,
            "POST",
            "/api/action",
            Some(&token),
            "action=set_installed&features=voice-isolation",
        );
        assert_eq!(status, 200, "{}", body);
        let state = features::FeatureState::load_or_default(&profile, features::now_unix()).unwrap();
        assert_eq!(state.installed, vec!["voice-isolation".to_string()]);

        // Recommendation settings off/on via UI action.
        let (status, body) = request(
            addr,
            "POST",
            "/api/action",
            Some(&token),
            "action=recommendations&enabled=false",
        );
        assert_eq!(status, 200, "{}", body);
        let state = features::FeatureState::load_or_default(&profile, features::now_unix()).unwrap();
        assert!(!state.recommendations.enabled);

        // Unknown feature is rejected with a JSON error.
        let (status, body) = request(
            addr,
            "POST",
            "/api/action",
            Some(&token),
            "action=install&features=nope",
        );
        assert_eq!(status, 400);
        assert!(body.contains("unknown feature"));

        drop(server);
        let _ = std::fs::remove_dir_all(profile.parent().unwrap());
    }

    #[test]
    fn parses_query_and_id_lists() {
        let map = parse_pairs("action=install&features=voice-isolation%2Cauto-level&x=a+b");
        assert_eq!(map.get("action").map(String::as_str), Some("install"));
        assert_eq!(map.get("x").map(String::as_str), Some("a b"));
        assert_eq!(
            parse_id_list(map.get("features").unwrap()),
            vec!["voice-isolation".to_string(), "auto-level".to_string()]
        );
        assert!(parse_id_list(" , ").is_empty());
    }
}
