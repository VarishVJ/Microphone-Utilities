//! Automatic updates from GitHub Releases (Windows).
//!
//! The updater checks the repository's latest GitHub release. Installed copies
//! download the release MSI; portable copies download the Windows x64 zip (full
//! app with window and tray). In both cases it also downloads
//! `SHA256SUMS.txt` with `curl.exe`, verifies the downloaded file's hash,
//! extracts `microphone-utilities.exe` from the zip (and checks it against the
//! archive's inner `SHA256SUMS.txt` when present), and stages the payload
//! beside `profile.toml` under `updates/`. The staged payload's own SHA-256 is
//! recorded in `pending.json`. A generated PowerShell helper waits for the
//! running process to exit, re-checks that stored hash on the staged payload
//! before doing anything, then swaps the executable (or runs the MSI) and
//! optionally starts the new version again.
//!
//! Install timing (`update_mode` in `settings.toml`):
//! - `immediate`: install and restart as soon as an update is ready.
//! - `background`: install at the next app exit and restart automatically.
//! - `on-exit`: install when the app exits (no automatic restart).
//! - `next-launch`: keep the update staged and apply it when the app starts.

use crate::config::{self, Config};
use crate::features;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_REPO: &str = "VarishVJ/Microphone-Utilities";
const USER_AGENT: &str = concat!("Microphone-Utilities/", env!("CARGO_PKG_VERSION"));
const UPDATE_EXE_NAME: &str = "microphone-utilities.exe";
const PENDING_FILE: &str = "pending.json";
const STATUS_FILE: &str = "update-status.toml";
const APPLY_LOCK_FILE: &str = "apply-update.lock";
const APPLY_LOG_FILE: &str = "apply-update.log";
const UPDATE_CHECK_LOCK: &str = "Local\\Microphone Utilities update check";
const UPDATE_STAGE_LOCK: &str = "Local\\Microphone Utilities update stage";
const UPDATE_APPLY_LOCK: &str = "Local\\Microphone Utilities update apply";
const CHILD_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_UPDATE_BYTES: &str = "209715200";
const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a scheduled swap lock file is treated as active. The helper
/// inherits the file at start so a second app launch does not schedule a
/// duplicate swap while the first one is starting.
const APPLY_LOCK_GRACE: Duration = Duration::from_secs(45);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateMode {
    Immediate,
    Background,
    OnExit,
    NextLaunch,
}

impl UpdateMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value
            .trim()
            .to_ascii_lowercase()
            .replace('_', "-")
            .as_str()
        {
            "immediate" => Some(Self::Immediate),
            "background" => Some(Self::Background),
            "on-exit" | "onexit" => Some(Self::OnExit),
            "next-launch" | "nextlaunch" => Some(Self::NextLaunch),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Immediate => "immediate",
            Self::Background => "background",
            Self::OnExit => "on-exit",
            Self::NextLaunch => "next-launch",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Immediate => "Immediately",
            Self::Background => "In the background",
            Self::OnExit => "When the app is closed",
            Self::NextLaunch => "On the next launch",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Immediate => "Install as soon as an update is downloaded and restart the app.",
            Self::Background => "Download silently while the app runs; install when the app exits and reopen it with the new version.",
            Self::OnExit => "Install when you close the app. It does not reopen automatically.",
            Self::NextLaunch => "Keep the update ready and install it the next time the app starts.",
        }
    }

    pub fn from_config(cfg: &Config) -> Self {
        Self::parse(&cfg.update_mode).unwrap_or(Self::NextLaunch)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct UpdateStatus {
    #[serde(default)]
    state: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    latest_version: Option<String>,
    #[serde(default)]
    last_checked: Option<u64>,
}

static STATUS: OnceLock<Mutex<UpdateStatus>> = OnceLock::new();
static CHECKING: AtomicBool = AtomicBool::new(false);
/// Guards against scheduling the swap helper twice from the same process
/// (for example: immediate install in the control loop, then again at exit).
#[cfg(windows)]
static APPLY_SCHEDULED: AtomicBool = AtomicBool::new(false);

fn status_lock() -> &'static Mutex<UpdateStatus> {
    STATUS.get_or_init(|| {
        Mutex::new(UpdateStatus {
            state: "idle".to_string(),
            message: "Not checked yet.".to_string(),
            latest_version: None,
            last_checked: None,
        })
    })
}

fn status_snapshot() -> UpdateStatus {
    let guard = status_lock();
    let s = guard.lock().unwrap_or_else(|e| e.into_inner());
    s.clone()
}

fn set_status(state: &str, message: String, latest_version: Option<String>, last_checked: Option<u64>) {
    let guard = status_lock();
    let mut s = guard.lock().unwrap_or_else(|e| e.into_inner());
    s.state = state.to_string();
    s.message = message;
    if latest_version.is_some() {
        s.latest_version = latest_version;
    }
    if last_checked.is_some() {
        s.last_checked = last_checked;
    }
}

pub fn is_busy() -> bool {
    CHECKING.load(Ordering::SeqCst)
}

/// Clears `CHECKING` on every exit path, including panics and early returns.
struct CheckFlagGuard;
impl Drop for CheckFlagGuard {
    fn drop(&mut self) {
        CHECKING.store(false, Ordering::SeqCst);
    }
}

/// Persist the status beside the staged update so a separately launched GUI
/// or tray process can show the latest version and last-checked time.
fn save_status(profile_path: &Path, status: &UpdateStatus) {
    let dir = updates_dir(profile_path);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(text) = toml::to_string_pretty(status) {
        let _ = config::write_atomic(&dir.join(STATUS_FILE), &text);
    }
}

fn save_current_status(profile_path: &Path) {
    let status = status_snapshot();
    save_status(profile_path, &status);
}

fn load_persisted_status(profile_path: &Path) -> Option<UpdateStatus> {
    let text = std::fs::read_to_string(updates_dir(profile_path).join(STATUS_FILE)).ok()?;
    toml::from_str(&text).ok()
}

/// Local process status when it has real information; otherwise fall back to
/// the persisted status written by another process (for example the live
/// processor or tray helper).
fn effective_status(profile_path: &Path) -> UpdateStatus {
    let local = status_snapshot();
    if local.state.is_empty() || (local.state == "idle" && local.last_checked.is_none()) {
        if let Some(saved) = load_persisted_status(profile_path) {
            if !saved.state.is_empty() {
                let stale_install =
                    saved.state == "installing" && staged_update(profile_path).is_none();
                if !stale_install {
                    return saved;
                }
            }
        }
    }
    local
}

pub fn auto_check_interval() -> Duration {
    AUTO_CHECK_INTERVAL
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagedUpdate {
    pub version: String,
    pub tag: String,
    /// File name of the staged executable inside the `updates/` directory.
    pub exe: String,
    pub sha256: String,
    pub downloaded_at: u64,
    /// Staged payload: "exe" (portable executable swap) or "msi" (Windows
    /// Installer package that updates the installed app and its ARP version).
    #[serde(default)]
    pub kind: String,
}

impl StagedUpdate {
    pub fn is_msi(&self) -> bool {
        self.kind.eq_ignore_ascii_case("msi")
            || self.exe.to_ascii_lowercase().ends_with(".msi")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub notes: String,
    pub assets: Vec<ReleaseAsset>,
}

pub fn updates_dir(profile_path: &Path) -> PathBuf {
    profile_path.with_file_name("updates")
}

pub fn pending_path(profile_path: &Path) -> PathBuf {
    updates_dir(profile_path).join(PENDING_FILE)
}

/// Read the staged update metadata if the staged executable still exists.
pub fn staged_update(profile_path: &Path) -> Option<StagedUpdate> {
    let text = std::fs::read_to_string(pending_path(profile_path)).ok()?;
    let staged: StagedUpdate = toml::from_str(&text).ok()?;
    if staged.exe.is_empty()
        || staged.exe.contains('/')
        || staged.exe.contains('\\')
        || staged.exe.contains("..")
    {
        return None;
    }
    let exe = updates_dir(profile_path).join(&staged.exe);
    if exe.is_file() {
        Some(staged)
    } else {
        None
    }
}

/// True when a staged update exists and is newer than the running version.
pub fn has_newer_staged_update(profile_path: &Path) -> bool {
    staged_update(profile_path)
        .map(|s| is_newer(&s.version, CURRENT_VERSION))
        .unwrap_or(false)
}

/// True when this executable runs from an installed folder (MSI or setup.exe),
/// which has the `.mu-install` marker beside it. Installed copies update with
/// the release MSI so Windows Installer updates the "Installed apps" version.
pub fn is_installed_copy() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(".mu-install").is_file()))
        .unwrap_or(false)
}

fn update_feature_installed(profile_path: &Path) -> bool {
    features::FeatureState::load_or_default(profile_path, features::now_unix())
        .map(|s| s.is_installed("auto-update"))
        .unwrap_or(false)
}

/// Remove a staged update (used when the auto-update feature is uninstalled).
/// Takes the cross-process stage lock so an in-flight download cannot publish
/// after cleanup, and removes every staged executable variant.
pub fn discard_pending(profile_path: &Path) {
    let _lock = crate::instance::lock_wait(UPDATE_STAGE_LOCK, 5000).ok().flatten();
    let dir = updates_dir(profile_path);
    let _ = std::fs::remove_file(dir.join(PENDING_FILE));
    let _ = std::fs::remove_file(dir.join("apply-update.ps1"));
    let _ = std::fs::remove_file(dir.join(APPLY_LOCK_FILE));
    let _ = std::fs::remove_file(dir.join(APPLY_LOG_FILE));
    let _ = std::fs::remove_file(dir.join(STATUS_FILE));
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let is_staged_exe = name.starts_with("microphone-utilities")
                && (name.ends_with(".exe") || name.ends_with(".msi"));
            let is_temp = name.starts_with("download-") || name.ends_with(".tmp");
            if path.is_dir() && is_temp {
                let _ = std::fs::remove_dir_all(&path);
            } else if path.is_file() && (is_staged_exe || is_temp) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Semver helpers
// ---------------------------------------------------------------------------

fn normalize_version(tag: &str) -> String {
    tag.trim()
        .trim_start_matches(['v', 'V'])
        .trim()
        .to_string()
}

fn parse_semver(version: &str) -> Option<(u64, u64, u64, bool)> {
    let v = version.trim().trim_start_matches(['v', 'V']);
    let core_pre = v.split('+').next().unwrap_or(v);
    let (core, prerelease) = match core_pre.split_once('-') {
        Some((c, _)) => (c, true),
        None => (core_pre, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    Some((major, minor, patch, prerelease))
}

/// True when `latest` is a newer semantic version than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(a), Some(b)) = (parse_semver(latest), parse_semver(current)) else {
        return false;
    };
    let av = (a.0, a.1, a.2);
    let bv = (b.0, b.1, b.2);
    av > bv || (av == bv && !a.3 && b.3)
}

// ---------------------------------------------------------------------------
// Minimal JSON parser (only what the GitHub release API needs)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(a) => Some(a),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> Result<Json> {
        self.skip_ws();
        let b = *self
            .bytes
            .get(self.pos)
            .ok_or_else(|| anyhow!("unexpected end of JSON"))?;
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => Ok(Json::String(self.parse_string()?)),
            b't' => {
                self.expect_literal(b"true")?;
                Ok(Json::Bool(true))
            }
            b'f' => {
                self.expect_literal(b"false")?;
                Ok(Json::Bool(false))
            }
            b'n' => {
                self.expect_literal(b"null")?;
                Ok(Json::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_number(),
            other => bail!("unexpected character '{}' in JSON", other as char),
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<()> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            bail!("invalid JSON literal")
        }
    }

    fn parse_hex4(&mut self) -> Result<u32> {
        if self.pos + 4 > self.bytes.len() {
            bail!("truncated JSON unicode escape");
        }
        let mut value = 0u32;
        for &b in &self.bytes[self.pos..self.pos + 4] {
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'f' => (b - b'a' + 10) as u32,
                b'A'..=b'F' => (b - b'A' + 10) as u32,
                _ => bail!("invalid JSON unicode escape"),
            };
            value = (value << 4) | digit;
        }
        self.pos += 4;
        Ok(value)
    }

    fn push_codepoint(out: &mut Vec<u8>, cp: u32) {
        if let Some(ch) = char::from_u32(cp) {
            let mut buf = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        } else {
            out.extend_from_slice("\u{FFFD}".as_bytes());
        }
    }

    fn parse_string(&mut self) -> Result<String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            bail!("expected JSON string");
        }
        self.pos += 1;
        let mut out: Vec<u8> = Vec::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            match b {
                b'"' => {
                    return String::from_utf8(out).context("JSON string is not valid UTF-8");
                }
                b'\\' => {
                    let esc = *self
                        .bytes
                        .get(self.pos)
                        .ok_or_else(|| anyhow!("unterminated JSON escape"))?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let cp = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&cp) {
                                if self.bytes.get(self.pos) == Some(&b'\\')
                                    && self.bytes.get(self.pos + 1) == Some(&b'u')
                                {
                                    self.pos += 2;
                                    let low = self.parse_hex4()?;
                                    if (0xDC00..=0xDFFF).contains(&low) {
                                        let combined =
                                            0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
                                        Self::push_codepoint(&mut out, combined);
                                    } else {
                                        Self::push_codepoint(&mut out, 0xFFFD);
                                    }
                                } else {
                                    Self::push_codepoint(&mut out, 0xFFFD);
                                }
                            } else {
                                Self::push_codepoint(&mut out, cp);
                            }
                        }
                        _ => bail!("invalid JSON escape"),
                    }
                }
                _ => out.push(b),
            }
        }
        bail!("unterminated JSON string")
    }

    fn parse_number(&mut self) -> Result<Json> {
        let start = self.pos;
        while self.pos < self.bytes.len()
            && matches!(
                self.bytes[self.pos],
                b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
            )
        {
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .context("invalid JSON number")?;
        let n = text.parse::<f64>().context("invalid JSON number")?;
        Ok(Json::Number(n))
    }

    fn parse_array(&mut self) -> Result<Json> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(&b',') => {
                    self.pos += 1;
                }
                Some(&b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                _ => bail!("expected ',' or ']' in JSON array"),
            }
        }
    }

    fn parse_object(&mut self) -> Result<Json> {
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Json::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                bail!("expected ':' in JSON object");
            }
            self.pos += 1;
            let value = self.parse_value()?;
            entries.push((key, value));
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(&b',') => {
                    self.pos += 1;
                }
                Some(&b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(entries));
                }
                _ => bail!("expected ',' or '}}' in JSON object"),
            }
        }
    }
}

fn parse_json(input: &str) -> Result<Json> {
    let mut parser = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    let value = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        bail!("trailing data after JSON value");
    }
    Ok(value)
}

fn parse_release(json: &str) -> Result<ReleaseInfo> {
    let root = parse_json(json)?;
    let tag = root
        .get("tag_name")
        .and_then(Json::as_str)
        .ok_or_else(|| anyhow!("release JSON has no tag_name"))?
        .trim()
        .to_string();
    let version = normalize_version(&tag);
    if parse_semver(&version).is_none() {
        bail!("release tag '{}' is not a semantic version", tag);
    }
    let notes = root
        .get("body")
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_string();
    let mut assets = Vec::new();
    if let Some(items) = root.get("assets").and_then(Json::as_array) {
        for item in items {
            let name = item
                .get("name")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string();
            let url = item
                .get("browser_download_url")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string();
            if !name.is_empty() && !url.is_empty() {
                assets.push(ReleaseAsset { name, url });
            }
        }
    }
    Ok(ReleaseInfo {
        version,
        tag,
        notes,
        assets,
    })
}

fn find_asset<'a>(assets: &'a [ReleaseAsset], name: &str) -> Option<&'a ReleaseAsset> {
    assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(name))
}

fn select_update_asset<'a>(assets: &'a [ReleaseAsset]) -> Option<&'a ReleaseAsset> {
    let lower = |a: &&ReleaseAsset| a.name.to_ascii_lowercase();
    let is_windows_x64 = |a: &&ReleaseAsset| lower(a).contains("windows-x64");
    // Releases ship one Windows x64 ZIP with the full app (window + tray).
    // Prefer the windows-x64 asset and ignore other architectures (for example
    // windows-arm64) when a matching x64 archive exists.
    assets
        .iter()
        .find(|a| is_windows_x64(a) && lower(a).ends_with(".zip"))
        .or_else(|| assets.iter().find(|a| lower(a).ends_with(".zip")))
}

fn select_msi_asset<'a>(assets: &'a [ReleaseAsset]) -> Option<&'a ReleaseAsset> {
    let is_x64_msi = |a: &&ReleaseAsset| {
        let name = a.name.to_ascii_lowercase();
        name.contains("windows-x64") && name.ends_with(".msi")
    };
    let is_msi = |a: &&ReleaseAsset| a.name.to_ascii_lowercase().ends_with(".msi");
    assets
        .iter()
        .find(is_x64_msi)
        .or_else(|| assets.iter().find(is_msi))
}

fn sha256_for(sums_text: &str, file_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        let name = name.trim_start_matches('*');
        if name == file_name
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Network / staging (Windows helpers)
// ---------------------------------------------------------------------------

fn command_hidden(program: &str, args: &[String]) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Read a child's stdout/stderr while it runs, enforcing a hard deadline so a
/// hung PowerShell or curl cannot stall the update worker forever.
fn run_capture(program: &str, args: &[String]) -> Result<Vec<u8>> {
    use std::io::Read;
    use std::process::Stdio;
    let mut cmd = command_hidden(program, args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to run {}", program))?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = out_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = err_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = std::time::Instant::now() + CHILD_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_reader.join();
                    let _ = err_reader.join();
                    bail!("{} timed out after {} s", program, CHILD_TIMEOUT.as_secs());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_reader.join();
                let _ = err_reader.join();
                return Err(anyhow!("failed while waiting for {}: {}", program, e));
            }
        }
    };
    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        let last_line = detail.lines().last().unwrap_or("").to_string();
        bail!("{} failed ({}): {}", program, status, last_line);
    }
    Ok(stdout)
}

fn fetch_release_json() -> Result<String> {
    if !cfg!(windows) {
        bail!("automatic updates are only supported on Windows builds");
    }
    let repo = std::env::var("MU_UPDATE_REPO")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_REPO.to_string());
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo);
    let args = vec![
        "-fsSL".to_string(),
        "--proto".to_string(),
        "=https".to_string(),
        "--tlsv1.2".to_string(),
        "--connect-timeout".to_string(),
        "15".to_string(),
        "--max-time".to_string(),
        "30".to_string(),
        "-H".to_string(),
        format!("User-Agent: {}", USER_AGENT),
        "-H".to_string(),
        "Accept: application/vnd.github+json".to_string(),
        url,
    ];
    let out = run_capture("curl.exe", &args).context("failed to query GitHub Releases")?;
    String::from_utf8(out).context("GitHub release response was not UTF-8")
}

fn download_file(url: &str, dest: &Path) -> Result<()> {
    if !url.starts_with("https://") {
        bail!("refusing to download from a non-HTTPS URL: {}", url);
    }
    let args = vec![
        "-fsSL".to_string(),
        "--proto".to_string(),
        "=https".to_string(),
        "--tlsv1.2".to_string(),
        "--connect-timeout".to_string(),
        "15".to_string(),
        "--max-time".to_string(),
        "300".to_string(),
        "--max-filesize".to_string(),
        MAX_UPDATE_BYTES.to_string(),
        "-H".to_string(),
        format!("User-Agent: {}", USER_AGENT),
        "-o".to_string(),
        dest.to_string_lossy().into_owned(),
        url.to_string(),
    ];
    run_capture("curl.exe", &args).with_context(|| format!("failed to download {}", url))?;
    Ok(())
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn powershell_args(script: &str) -> Vec<String> {
    vec![
        "-NoProfile".to_string(),
        "-NonInteractive".to_string(),
        "-ExecutionPolicy".to_string(),
        "Bypass".to_string(),
        "-Command".to_string(),
        script.to_string(),
    ]
}

fn powershell_sha256(path: &Path) -> Result<String> {
    let script = format!(
        "(Get-FileHash -LiteralPath {} -Algorithm SHA256).Hash",
        ps_quote(&path.to_string_lossy())
    );
    let out = run_capture("powershell", &powershell_args(&script))
        .context("failed to hash the downloaded update")?;
    let hash = String::from_utf8_lossy(&out)
        .trim()
        .trim_matches('"')
        .to_ascii_lowercase();
    if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("unexpected SHA-256 output: {}", hash);
    }
    Ok(hash)
}

fn powershell_expand_zip(zip: &Path, dest: &Path) -> Result<()> {
    let script = format!(
        "$ErrorActionPreference='Stop'; Expand-Archive -LiteralPath {} -DestinationPath {} -Force",
        ps_quote(&zip.to_string_lossy()),
        ps_quote(&dest.to_string_lossy())
    );
    run_capture("powershell", &powershell_args(&script))
        .context("failed to extract the downloaded update package")?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn download_and_stage(
    profile_path: &Path,
    version: &str,
    tag: &str,
    kind: &str,
    asset_name: &str,
    asset_url: &str,
    sums_name: &str,
    sums_url: &str,
) -> Result<StagedUpdate> {
    let _ = sums_name;
    // Serialize staging across processes (live processor, tray helper, GUI,
    // CLI). The old staged executable and metadata stay intact until the new
    // pair is fully downloaded, verified and published atomically.
    let _stage_lock = crate::instance::lock_wait(UPDATE_STAGE_LOCK, 10_000)?
        .ok_or_else(|| anyhow!("another update is already being downloaded"))?;
    if !update_feature_installed(profile_path) {
        bail!("the auto-update feature is not installed; refusing to stage an update");
    }
    let safe_version: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    if safe_version.is_empty() || safe_version != version {
        bail!("release version '{}' is not safe for a file name", version);
    }
    let dir = updates_dir(profile_path);
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create update directory {}", dir.display()))?;
    let temp = dir.join(format!("download-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp)?;
    let result = (|| -> Result<StagedUpdate> {
        if kind == "msi" {
            let msi_path = temp.join("update.msi");
            download_file(asset_url, &msi_path)?;
            let sums_path = temp.join("SHA256SUMS.txt");
            download_file(sums_url, &sums_path)?;
            let sums_text = std::fs::read_to_string(&sums_path)
                .context("downloaded checksum file was not UTF-8")?;
            let expected = sha256_for(&sums_text, asset_name)
                .ok_or_else(|| anyhow!("SHA256SUMS.txt has no checksum for {}", asset_name))?;
            let actual = powershell_sha256(&msi_path)?;
            if !actual.eq_ignore_ascii_case(&expected) {
                bail!(
                    "downloaded update checksum mismatch (expected {}, got {})",
                    expected,
                    actual
                );
            }
            if !update_feature_installed(profile_path) {
                bail!("the auto-update feature was uninstalled during the download");
            }
            let msi_name = format!("microphone-utilities-v{}-{}.msi", safe_version, &actual[..12]);
            let dest_msi = dir.join(&msi_name);
            let tmp_msi = dir.join(format!("{}.tmp", msi_name));
            let _ = std::fs::remove_file(&tmp_msi);
            std::fs::rename(&msi_path, &tmp_msi)
                .with_context(|| format!("failed to stage {}", dest_msi.display()))?;
            let _ = std::fs::remove_file(&dest_msi);
            if let Err(e) = std::fs::rename(&tmp_msi, &dest_msi) {
                let _ = std::fs::remove_file(&tmp_msi);
                return Err(e).with_context(|| format!("failed to stage {}", dest_msi.display()));
            }
            let staged = StagedUpdate {
                version: version.to_string(),
                tag: tag.to_string(),
                exe: msi_name.clone(),
                sha256: actual,
                downloaded_at: features::now_unix(),
                kind: "msi".to_string(),
            };
            let text = toml::to_string_pretty(&staged).context("failed to serialize pending update")?;
            if let Err(e) = config::write_atomic(&pending_path(profile_path), &text) {
                let _ = std::fs::remove_file(&dest_msi);
                return Err(e);
            }
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    let staged_file = name.starts_with("microphone-utilities")
                        && (name.ends_with(".exe") || name.ends_with(".msi"));
                    if staged_file && name != msi_name {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
            return Ok(staged);
        }
        let zip_path = temp.join("update.zip");
        download_file(asset_url, &zip_path)?;
        let sums_path = temp.join("SHA256SUMS.txt");
        download_file(sums_url, &sums_path)?;
        let sums_text = std::fs::read_to_string(&sums_path)
            .context("downloaded checksum file was not UTF-8")?;
        let expected = sha256_for(&sums_text, asset_name)
            .ok_or_else(|| anyhow!("SHA256SUMS.txt has no checksum for {}", asset_name))?;
        let actual = powershell_sha256(&zip_path)?;
        if !actual.eq_ignore_ascii_case(&expected) {
            bail!(
                "downloaded update checksum mismatch (expected {}, got {})",
                expected,
                actual
            );
        }
        let extract = temp.join("extract");
        powershell_expand_zip(&zip_path, &extract)?;
        let new_exe = extract.join(UPDATE_EXE_NAME);
        if !new_exe.is_file() {
            bail!(
                "downloaded update package does not contain {}",
                UPDATE_EXE_NAME
            );
        }
        // The ZIP hash above proves the archive arrived intact. The swap helper
        // re-hashes the extracted executable right before replacing the app, so
        // record the executable's own SHA-256 (not the ZIP's). If the archive
        // ships its inner SHA256SUMS.txt (our release ZIPs do), verify the
        // extracted executable against that too before staging it.
        let exe_sha256 = powershell_sha256(&new_exe)?;
        let inner_sums = extract.join("SHA256SUMS.txt");
        if inner_sums.is_file() {
            let inner_text = std::fs::read_to_string(&inner_sums)
                .context("downloaded update package checksum file was not UTF-8")?;
            let inner_expected = sha256_for(&inner_text, UPDATE_EXE_NAME).ok_or_else(|| {
                anyhow!(
                    "update package SHA256SUMS.txt has no checksum for {}",
                    UPDATE_EXE_NAME
                )
            })?;
            if !exe_sha256.eq_ignore_ascii_case(&inner_expected) {
                bail!(
                    "downloaded update executable checksum mismatch (expected {}, got {})",
                    inner_expected,
                    exe_sha256
                );
            }
        }
        // Re-check right before publishing: uninstalling auto-update while the
        // download ran must not leave a staged update behind.
        if !update_feature_installed(profile_path) {
            bail!("the auto-update feature was uninstalled during the download");
        }
        let exe_name = format!("microphone-utilities-v{}-{}.exe", safe_version, &exe_sha256[..12]);
        let dest_exe = dir.join(&exe_name);
        let tmp_exe = dir.join(format!("{}.tmp", exe_name));
        let _ = std::fs::remove_file(&tmp_exe);
        std::fs::rename(&new_exe, &tmp_exe)
            .with_context(|| format!("failed to stage {}", dest_exe.display()))?;
        let _ = std::fs::remove_file(&dest_exe);
        if let Err(e) = std::fs::rename(&tmp_exe, &dest_exe) {
            let _ = std::fs::remove_file(&tmp_exe);
            return Err(e).with_context(|| format!("failed to stage {}", dest_exe.display()));
        }
        let staged = StagedUpdate {
            version: version.to_string(),
            tag: tag.to_string(),
            exe: exe_name.clone(),
            sha256: exe_sha256,
            downloaded_at: features::now_unix(),
            kind: "exe".to_string(),
        };
        let text = toml::to_string_pretty(&staged).context("failed to serialize pending update")?;
        if let Err(e) = config::write_atomic(&pending_path(profile_path), &text) {
            // Keep the previous stage valid if publishing the new metadata fails.
            let _ = std::fs::remove_file(&dest_exe);
            return Err(e);
        }
        // Publication succeeded: remove older staged executables and MSIs now.
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let staged_file = name.starts_with("microphone-utilities")
                    && (name.ends_with(".exe") || name.ends_with(".msi"));
                if staged_file && name != exe_name {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        Ok(staged)
    })();
    let _ = std::fs::remove_dir_all(&temp);
    result
}

fn run_check_inner(profile_path: &Path) -> Result<String> {
    let settings = config::settings_path(profile_path);
    let cfg = Config::load(&settings).unwrap_or_default();
    let mode = UpdateMode::from_config(&cfg);
    set_status("checking", "Checking for updates...".to_string(), None, None);
    save_current_status(profile_path);

    let json = fetch_release_json()?;
    let release = parse_release(&json)?;
    let now = features::now_unix();
    set_status(
        "checking",
        format!("Latest release: v{}.", release.version),
        Some(release.version.clone()),
        Some(now),
    );
    save_current_status(profile_path);

    if !is_newer(&release.version, CURRENT_VERSION) {
        let msg = format!("You are on the latest version (v{}).", CURRENT_VERSION);
        set_status(
            "up-to-date",
            msg.clone(),
            Some(CURRENT_VERSION.to_string()),
            Some(now),
        );
        return Ok(msg);
    }

    // Installed copies update with the release MSI so Windows Installer
    // updates the app files and the "Installed apps" version. Portable copies
    // keep the lightweight executable swap.
    let wants_msi = is_installed_copy();
    let msi = if wants_msi {
        select_msi_asset(&release.assets)
    } else {
        None
    };
    let kind = if msi.is_some() { "msi" } else { "exe" };
    let zip = match msi {
        Some(asset) => asset,
        None => {
            select_update_asset(&release.assets).ok_or_else(|| {
                anyhow!(
                    "release v{} has no Windows update package (.zip or .msi)",
                    release.version
                )
            })?
        }
    };
    let sums = find_asset(&release.assets, "SHA256SUMS.txt").ok_or_else(|| {
        anyhow!(
            "release v{} is missing SHA256SUMS.txt; refusing to update without a checksum",
            release.version
        )
    })?;
    let zip_name = zip.name.clone();
    let zip_url = zip.url.clone();
    let sums_name = sums.name.clone();
    let sums_url = sums.url.clone();
    let version = release.version.clone();
    let tag = release.tag.clone();

    set_status(
        "downloading",
        format!("Downloading v{} ({})...", version, zip_name),
        Some(version.clone()),
        Some(now),
    );
    save_current_status(profile_path);
    let staged = download_and_stage(
        profile_path,
        &version,
        &tag,
        kind,
        &zip_name,
        &zip_url,
        &sums_name,
        &sums_url,
    )?;
    let msg = format!(
        "Update v{} downloaded. Install timing: {} - {}",
        staged.version,
        mode.label(),
        mode.description()
    );
    set_status("ready", msg.clone(), Some(staged.version), Some(now));
    Ok(msg)
}

fn check_and_store(profile_path: &Path) -> Result<String> {
    let result = run_check_inner(profile_path);
    if let Err(e) = &result {
        set_status("error", format!("{:#}", e), None, None);
    }
    let status = status_snapshot();
    save_status(profile_path, &status);
    result
}

/// Run a full check/download synchronously (used by the CLI).
pub fn check_blocking(profile_path: &Path) -> Result<String> {
    if !cfg!(windows) {
        bail!("automatic updates are only supported on Windows builds");
    }
    if !update_feature_installed(profile_path) {
        bail!("the auto-update feature is not installed; install it before checking for updates");
    }
    if CHECKING.swap(true, Ordering::SeqCst) {
        bail!("an update check is already running");
    }
    let _flag = CheckFlagGuard;
    let _lock = crate::instance::lock_wait(UPDATE_CHECK_LOCK, 2000)?
        .ok_or_else(|| anyhow!("another Microphone Utilities process is already checking for updates"))?;
    check_and_store(profile_path)
}

/// Start a background check/download. Returns immediately.
pub fn request_check(profile_path: &Path) -> Result<String> {
    if !cfg!(windows) {
        bail!("automatic updates are only supported on Windows builds");
    }
    if !update_feature_installed(profile_path) {
        bail!("the auto-update feature is not installed; install it before checking for updates");
    }
    if CHECKING.swap(true, Ordering::SeqCst) {
        return Ok("An update check is already running.".to_string());
    }
    set_status("checking", "Checking for updates...".to_string(), None, None);
    let starting = status_snapshot();
    save_status(profile_path, &starting);
    let path = profile_path.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("mu-update".into())
        .spawn(move || {
            let _flag = CheckFlagGuard;
            let _lock = match crate::instance::lock_wait(UPDATE_CHECK_LOCK, 2000) {
                Ok(Some(lock)) => lock,
                Ok(None) => {
                    // Do not leave the UI stuck on "Checking..." when another
                    // process owns the check. Keep a non-busy local state and
                    // do not overwrite the other process's persisted status.
                    set_status(
                        "idle",
                        "Another Microphone Utilities process is already checking for updates."
                            .to_string(),
                        None,
                        None,
                    );
                    return;
                }
                Err(e) => {
                    let msg = format!("{:#}", e);
                    set_status("error", msg, None, None);
                    let status = status_snapshot();
                    save_status(&path, &status);
                    return;
                }
            };
            let result = check_and_store(&path);
            if let Err(e) = result {
                eprintln!("[Microphone Utilities] update check failed: {:#}", e);
            }
        });
    if let Err(e) = spawned {
        CHECKING.store(false, Ordering::SeqCst);
        set_status(
            "error",
            format!("failed to start update thread: {}", e),
            None,
            None,
        );
        let status = status_snapshot();
        save_status(profile_path, &status);
        return Err(anyhow!("failed to start update thread: {}", e));
    }
    Ok("Checking for updates...".to_string())
}

// ---------------------------------------------------------------------------
// Applying a staged update
// ---------------------------------------------------------------------------

#[cfg(any(windows, test))]
fn quote_win_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    if !arg.chars().any(|c| c.is_whitespace() || c == '"') {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                out.push(c);
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// Filter arguments for relaunch after an update: drop only the `run` or
/// `update [install]` subcommand tokens while keeping every global option,
/// including options written after the subcommand.
#[cfg(any(windows, test))]
const RESTART_VALUE_OPTIONS: &[&str] = &[
    "--mode",
    "--input",
    "--output",
    "--gain-db",
    "--target-dbfs",
    "--isolation",
    "--presence-strength",
    "--spatial-itd-us",
    "--token",
    "--log-file",
    "--limiter-dbfs",
    "--latency-ms",
    "--noise-gate-strength",
    "--noise-gate-attack",
    "--update-mode",
    "--profile",
    "--ml-strength",
    "--ml-model",
    "--vad-model",
    "--aec-taps",
    "--debug-max-files",
    "--debug-seconds",
    "--seconds",
    "--sample-out",
    "--as",
    "--dir",
];

#[cfg(any(windows, test))]
fn restart_args_kept(args: &[String]) -> Vec<String> {
    let mut kept = Vec::new();
    let mut dropped_subcommand = false;
    let mut expect_value = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if expect_value {
            kept.push(arg.clone());
            expect_value = false;
            i += 1;
            continue;
        }
        if !dropped_subcommand && (arg == "run" || arg == "update") {
            dropped_subcommand = true;
            if arg == "update" && args.get(i + 1).map(String::as_str) == Some("install") {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        kept.push(arg.clone());
        if RESTART_VALUE_OPTIONS.contains(&arg.as_str()) {
            expect_value = true;
        }
        i += 1;
    }
    kept
}

#[cfg(any(windows, test))]
fn restart_args_string(args: &[String]) -> String {
    restart_args_kept(args)
        .iter()
        .map(|a| quote_win_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Arguments used when relaunching the app after an update.
#[cfg(windows)]
fn restart_args() -> String {
    let args: Vec<String> = std::env::args().skip(1).collect();
    restart_args_string(&args)
}

#[cfg(any(windows, test))]
#[allow(clippy::too_many_arguments)]
fn build_swap_script(
    wait_pid: u32,
    source: &Path,
    sha256: &str,
    target: &Path,
    args: &str,
    kind: &str,
    workdir: &Path,
    pending: &Path,
    script_path: &Path,
    restart: bool,
) -> String {
    let mut s = String::new();
    s.push('\u{feff}');
    s.push_str("$ErrorActionPreference = 'SilentlyContinue'\r\n");
    s.push_str(&format!("$waitPid = {}\r\n", wait_pid));
    s.push_str("for ($i = 0; $i -lt 900; $i++) { if (-not (Get-Process -Id $waitPid -ErrorAction SilentlyContinue)) { break }; Start-Sleep -Milliseconds 100 }\r\n");
    // Define the paths before the process-wait loop: the loop compares each
    // running process path against $dst.
    s.push_str(&format!(
        "$src = {}\r\n",
        ps_quote(&source.to_string_lossy())
    ));
    s.push_str(&format!(
        "$dst = {}\r\n",
        ps_quote(&target.to_string_lossy())
    ));
    // Wait for every Microphone Utilities process (GUI, tray helper, live
    // processor) that runs this executable to exit so the executable and
    // install folder are unlocked before the swap or the MSI install runs.
    let proc_name = target
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "microphone-utilities".to_string());
    s.push_str(&format!("$procName = {}\r\n", ps_quote(&proc_name)));
    s.push_str("for ($i = 0; $i -lt 900; $i++) { $busy = $false; try { $procs = Get-Process -Name $procName -ErrorAction SilentlyContinue; if ($procs) { foreach ($p in $procs) { $path = $null; try { $path = $p.Path } catch { }; if (-not $path -or ($path -ieq $dst)) { $busy = $true } } } } catch { }; if (-not $busy) { break }; Start-Sleep -Milliseconds 100 }\r\n");
    s.push_str("Start-Sleep -Milliseconds 250\r\n");
    let install_dir = workdir.to_path_buf();
    let updates = pending
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::temp_dir());
    let lock = updates.join(APPLY_LOCK_FILE);
    let log = updates.join(APPLY_LOG_FILE);
    s.push_str(&format!(
        "$log = {}\r\n",
        ps_quote(&log.to_string_lossy())
    ));
    s.push_str(&format!(
        "$lock = {}\r\n",
        ps_quote(&lock.to_string_lossy())
    ));
    s.push_str(&format!(
        "$installDir = {}\r\n",
        ps_quote(&install_dir.to_string_lossy())
    ));
    s.push_str(&format!("$kind = {}\r\n", ps_quote(kind)));
    s.push_str(&format!("$staged = {}\r\n", ps_quote(&source.to_string_lossy())));
    s.push_str("if (-not (Test-Path -LiteralPath $src)) { Add-Content -LiteralPath $log -Value ((Get-Date).ToString('o') + ' update failed: staged update file is missing'); Remove-Item -LiteralPath $lock -Force -ErrorAction SilentlyContinue; exit 0 }\r\n");
    // Verify the staged payload again right before installing. This catches
    // local tampering or bit rot that happened after the download check.
    s.push_str(&format!("$expected = {}\r\n", ps_quote(sha256)));
    s.push_str("$actual = ''\r\n");
    s.push_str("try { $actual = (Get-FileHash -LiteralPath $src -Algorithm SHA256 -ErrorAction Stop).Hash } catch { }\r\n");
    s.push_str("if (-not $actual -or $actual -ne $expected) {\r\n");
    s.push_str("  Add-Content -LiteralPath $log -Value ((Get-Date).ToString('o') + ' update failed: staged update checksum mismatch') -ErrorAction SilentlyContinue\r\n");
    s.push_str("  Remove-Item -LiteralPath $src -Force -ErrorAction SilentlyContinue\r\n");
    s.push_str(&format!(
        "  Remove-Item -LiteralPath {} -Force -ErrorAction SilentlyContinue\r\n",
        ps_quote(&pending.to_string_lossy())
    ));
    s.push_str("  Remove-Item -LiteralPath $lock -Force -ErrorAction SilentlyContinue\r\n");
    s.push_str("  exit 0\r\n");
    s.push_str("}\r\n");
    s.push_str("$ok = $false\r\n");
    s.push_str("$lastError = ''\r\n");
    let is_msi_build = kind.eq_ignore_ascii_case("msi");
    if is_msi_build {
        s.push_str("Add-Content -LiteralPath $log -Value ((Get-Date).ToString('o') + ' installing update with Windows Installer: ' + $src) -ErrorAction SilentlyContinue\r\n");
        // Windows Installer shows its own passive progress popup, upgrades the
        // installed app in place (same folder) and updates the Installed apps
        // version. Exit codes 0, 3010 and 1641 all mean success.
        s.push_str("try {\r\n");
        // msiexec parses the property after the closing quote; a trailing
        // backslash would escape that quote, so trim it from the folder.
        s.push_str("  $installArg = $installDir.TrimEnd('\\')\r\n");
        s.push_str("  if ($installArg -match '^[A-Za-z]:$') { $installArg = $installArg + '\\\\' }\r\n");
        s.push_str("  if (-not $installArg) { $installArg = $installDir }\r\n");
        s.push_str("  $argLine = '/i \"' + $src + '\" /passive /norestart INSTALLFOLDER=\"' + $installArg + '\"'\r\n");
        s.push_str("  $p = Start-Process -FilePath 'msiexec.exe' -ArgumentList $argLine -Wait -PassThru -ErrorAction Stop\r\n");
        s.push_str("  $code = $p.ExitCode\r\n");
        s.push_str("  if ($code -eq 0 -or $code -eq 3010 -or $code -eq 1641) { $ok = $true } else { $lastError = 'msiexec exit code ' + $code }\r\n");
        s.push_str("} catch { $lastError = $_.Exception.Message }\r\n");
        s.push_str("if ($ok) {\r\n");
        s.push_str(&format!(
            "  Remove-Item -LiteralPath {} -Force -ErrorAction SilentlyContinue\r\n",
            ps_quote(&pending.to_string_lossy())
        ));
        s.push_str("  Add-Content -LiteralPath $log -Value ((Get-Date).ToString('o') + ' update installed') -ErrorAction SilentlyContinue\r\n");
        s.push_str("  Remove-Item -LiteralPath $src -Force -ErrorAction SilentlyContinue\r\n");
        s.push_str("  Remove-Item -LiteralPath $lock -Force -ErrorAction SilentlyContinue\r\n");
        s.push_str(&format!(
            "  Remove-Item -LiteralPath {} -Force -ErrorAction SilentlyContinue\r\n",
            ps_quote(&script_path.to_string_lossy())
        ));
        if restart {
            if args.trim().is_empty() {
                s.push_str(&format!(
                    "  Start-Process -FilePath $dst -WorkingDirectory {}\r\n",
                    ps_quote(&workdir.to_string_lossy())
                ));
            } else {
                s.push_str(&format!(
                    "  Start-Process -FilePath $dst -ArgumentList {} -WorkingDirectory {}\r\n",
                    ps_quote(args),
                    ps_quote(&workdir.to_string_lossy())
                ));
            }
        }
        s.push_str("} else {\r\n");
        // Transient failures (another install in progress, locked folder) keep
        // the staged MSI and pending.json so the next launch can retry.
        s.push_str("  Add-Content -LiteralPath $log -Value ((Get-Date).ToString('o') + ' update install failed: ' + $lastError) -ErrorAction SilentlyContinue\r\n");
        s.push_str("  Remove-Item -LiteralPath $lock -Force -ErrorAction SilentlyContinue\r\n");
        s.push_str(&format!(
            "  Remove-Item -LiteralPath {} -Force -ErrorAction SilentlyContinue\r\n",
            ps_quote(&script_path.to_string_lossy())
        ));
        s.push_str("}\r\n");
    } else {
        s.push_str("for ($i = 0; $i -lt 120; $i++) { try { Copy-Item -LiteralPath $src -Destination $dst -Force -ErrorAction Stop; $ok = $true; break } catch { $lastError = $_.Exception.Message; Start-Sleep -Milliseconds 250 } }\r\n");
        s.push_str("if ($ok) {\r\n");
        s.push_str(&format!(
            "  Remove-Item -LiteralPath {} -Force -ErrorAction SilentlyContinue\r\n",
            ps_quote(&pending.to_string_lossy())
        ));
        if restart {
            if args.trim().is_empty() {
                s.push_str(&format!(
                    "  Start-Process -FilePath $dst -WorkingDirectory {}\r\n",
                    ps_quote(&workdir.to_string_lossy())
                ));
            } else {
                s.push_str(&format!(
                    "  Start-Process -FilePath $dst -ArgumentList {} -WorkingDirectory {}\r\n",
                    ps_quote(args),
                    ps_quote(&workdir.to_string_lossy())
                ));
            }
        }
        s.push_str("  Remove-Item -LiteralPath $src -Force -ErrorAction SilentlyContinue\r\n");
        s.push_str("  Remove-Item -LiteralPath $lock -Force -ErrorAction SilentlyContinue\r\n");
        s.push_str(&format!(
            "  Remove-Item -LiteralPath {} -Force -ErrorAction SilentlyContinue\r\n",
            ps_quote(&script_path.to_string_lossy())
        ));
        s.push_str("} else {\r\n");
        s.push_str("  Add-Content -LiteralPath $log -Value ((Get-Date).ToString('o') + ' update swap failed: could not replace ' + $dst + ': ' + $lastError) -ErrorAction SilentlyContinue\r\n");
        s.push_str("  Remove-Item -LiteralPath $lock -Force -ErrorAction SilentlyContinue\r\n");
        s.push_str("}\r\n");
    }
    s
}

/// Age of the scheduled-swap lock file, when present.
fn apply_lock_age(profile_path: &Path) -> Option<Duration> {
    let meta = std::fs::metadata(updates_dir(profile_path).join(APPLY_LOCK_FILE)).ok()?;
    meta.modified().ok()?.elapsed().ok()
}

fn apply_lock_recent(profile_path: &Path) -> bool {
    apply_lock_age(profile_path)
        .map(|age| age < APPLY_LOCK_GRACE)
        .unwrap_or(false)
}

#[cfg(windows)]
fn spawn_swap_script(
    profile_path: &Path,
    source: &Path,
    sha256: &str,
    target: &Path,
    args: &str,
    kind: &str,
    restart: bool,
) -> Result<()> {
    let dir = updates_dir(profile_path);
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create update directory {}", dir.display()))?;
    let script_path = dir.join("apply-update.ps1");
    let pending = pending_path(profile_path);
    let workdir = target
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| dir.clone());
    let script = build_swap_script(
        std::process::id(),
        source,
        sha256,
        target,
        args,
        kind,
        &workdir,
        &pending,
        &script_path,
        restart,
    );
    std::fs::write(&script_path, script)
        .with_context(|| format!("failed to write {}", script_path.display()))?;
    // Write the cross-process lock file before spawning the helper; the script
    // removes it on success or failure, and other processes skip scheduling
    // while a fresh lock exists.
    let lock_path = updates_dir(profile_path).join(APPLY_LOCK_FILE);
    let lock_text = format!("pid={}\nstarted={}\n", std::process::id(), features::now_unix());
    std::fs::write(&lock_path, lock_text)
        .with_context(|| format!("failed to write {}", lock_path.display()))?;
    let args = vec![
        "-NoProfile".to_string(),
        "-NonInteractive".to_string(),
        "-ExecutionPolicy".to_string(),
        "Bypass".to_string(),
        "-WindowStyle".to_string(),
        "Hidden".to_string(),
        "-File".to_string(),
        script_path.to_string_lossy().into_owned(),
    ];
    if let Err(e) = command_hidden("powershell", &args).spawn() {
        let _ = std::fs::remove_file(&lock_path);
        return Err(e).context("failed to launch the update installer script");
    }
    Ok(())
}

/// Schedule the staged update to replace the running executable after this
/// process exits. `restart` starts the updated app again. Returns `Ok(false)`
/// when nothing is staged or the auto-update feature is uninstalled.
pub fn apply_pending_after_exit(profile_path: &Path, restart: bool) -> Result<bool> {
    #[cfg(not(windows))]
    {
        let _ = (profile_path, restart);
        Ok(false)
    }
    #[cfg(windows)]
    {
        if !update_feature_installed(profile_path) {
            return Ok(false);
        }
        let Some(staged) = staged_update(profile_path) else {
            return Ok(false);
        };
        if !is_newer(&staged.version, CURRENT_VERSION) {
            return Ok(false);
        }
        if APPLY_SCHEDULED.swap(true, Ordering::SeqCst) {
            return Ok(false);
        }
        let schedule = (|| -> Result<bool> {
            let _apply_lock = match crate::instance::lock_wait(UPDATE_APPLY_LOCK, 2000)? {
                Some(lock) => lock,
                None => return Ok(false),
            };
            if apply_lock_recent(profile_path) {
                return Ok(false);
            }
            let source = updates_dir(profile_path).join(&staged.exe);
            let target = std::env::current_exe().context("failed to locate the current executable")?;
            let args = restart_args();
            let kind = if staged.is_msi() { "msi" } else { "exe" };
            spawn_swap_script(
                profile_path,
                &source,
                &staged.sha256,
                &target,
                &args,
                kind,
                restart,
            )?;
            set_status(
                "installing",
                format!("Installing update v{}...", staged.version),
                Some(staged.version.clone()),
                None,
            );
            save_current_status(profile_path);
            Ok(true)
        })();
        match schedule {
            Ok(scheduled) => {
                if !scheduled {
                    APPLY_SCHEDULED.store(false, Ordering::SeqCst);
                }
                Ok(scheduled)
            }
            Err(e) => {
                APPLY_SCHEDULED.store(false, Ordering::SeqCst);
                Err(e)
            }
        }
    }
}

/// Called on app startup: apply a staged update before audio/IPC are opened.
/// Returns true when the process should exit so the helper can swap it.
pub fn apply_pending_on_startup(profile_path: &Path) -> bool {
    #[cfg(not(windows))]
    {
        let _ = profile_path;
        false
    }
    #[cfg(windows)]
    {
        if !has_newer_staged_update(profile_path) {
            return false;
        }
        let cfg = Config::load(&config::settings_path(profile_path)).unwrap_or_default();
        let mode = UpdateMode::from_config(&cfg);
        // on-exit and background updates wait for the app to close; only
        // immediate/next-launch updates are installed during startup.
        if !matches!(mode, UpdateMode::Immediate | UpdateMode::NextLaunch) {
            return false;
        }
        let restart = mode != UpdateMode::OnExit;
        match apply_pending_after_exit(profile_path, restart) {
            Ok(true) => {
                eprintln!("[Microphone Utilities] installing staged update and restarting...");
                true
            }
            Ok(false) => {
                // Another launch already scheduled the swap moments ago. Exit
                // so its helper can replace this executable, unless nothing is
                // actually being applied.
                if apply_lock_recent(profile_path) && std::env::args().count() <= 1 {
                    eprintln!("[Microphone Utilities] update install is already pending; waiting for it.");
                    true
                } else {
                    false
                }
            }
            Err(e) => {
                eprintln!(
                    "[Microphone Utilities] could not schedule staged update: {:#}",
                    e
                );
                false
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Status formatting
// ---------------------------------------------------------------------------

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

pub fn state_json(profile_path: &Path) -> String {
    let cfg = Config::load(&config::settings_path(profile_path)).unwrap_or_default();
    let mode = UpdateMode::from_config(&cfg);
    let pending = staged_update(profile_path).filter(|s| is_newer(&s.version, CURRENT_VERSION));
    let s = effective_status(profile_path);
    let mut out = String::new();
    out.push('{');
    out.push_str(&format!(
        "\"current_version\":\"{}\",",
        json_escape(CURRENT_VERSION)
    ));
    out.push_str(&format!("\"state\":\"{}\",", json_escape(&s.state)));
    out.push_str(&format!("\"message\":\"{}\",", json_escape(&s.message)));
    match &s.latest_version {
        Some(v) => out.push_str(&format!("\"latest_version\":\"{}\",", json_escape(v))),
        None => out.push_str("\"latest_version\":null,"),
    }
    match &pending {
        Some(p) => out.push_str(&format!("\"pending_version\":\"{}\",", json_escape(&p.version))),
        None => out.push_str("\"pending_version\":null,"),
    }
    match s.last_checked {
        Some(t) => out.push_str(&format!("\"last_checked\":{},", t)),
        None => out.push_str("\"last_checked\":null,"),
    }
    out.push_str(&format!("\"auto_update\":{},", cfg.auto_update));
    out.push_str(&format!("\"update_mode\":\"{}\",", mode.as_str()));
    out.push_str("\"modes\":[");
    let modes = [
        UpdateMode::Immediate,
        UpdateMode::Background,
        UpdateMode::OnExit,
        UpdateMode::NextLaunch,
    ];
    for (i, m) in modes.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"{}\",\"label\":\"{}\",\"description\":\"{}\"}}",
            m.as_str(),
            json_escape(m.label()),
            json_escape(m.description())
        ));
    }
    out.push_str("]}");
    out
}

/// Save update preferences under the shared settings lock.
pub fn save_update_preferences(
    profile_path: &Path,
    auto_update: Option<bool>,
    update_mode: Option<&str>,
) -> Result<String> {
    let mode = match update_mode {
        Some(value) => Some(UpdateMode::parse(value).ok_or_else(|| {
            anyhow!("update_mode must be immediate, background, on-exit, or next-launch")
        })?),
        None => None,
    };
    let settings = config::settings_path(profile_path);
    let cfg = Config::update_settings(&settings, |cfg| {
        if let Some(auto) = auto_update {
            cfg.auto_update = auto;
        }
        if let Some(mode) = mode {
            cfg.update_mode = mode.as_str().to_string();
        }
    })?;
    let now = features::now_unix();
    let _ = features::mark_features_used(profile_path, &["auto-update"], now);
    Ok(format!(
        "Update settings saved: automatic checks {}; install timing '{}'",
        if cfg.auto_update { "on" } else { "off" },
        cfg.update_mode
    ))
}

/// Save update preferences (used by the native UI).
#[cfg(all(feature = "gui", windows))]
pub fn save_preferences(
    profile_path: &Path,
    auto_update: Option<bool>,
    update_mode: Option<&str>,
) -> Result<String> {
    save_update_preferences(profile_path, auto_update, update_mode)
}

/// Snapshot for the native GUI.
#[cfg(all(feature = "gui", windows))]
#[derive(Clone, Debug)]
pub struct UpdateView {
    pub current_version: String,
    pub state: String,
    pub message: String,
    pub pending_version: Option<String>,
    pub last_checked: Option<u64>,
    pub auto_update: bool,
    pub update_mode: String,
    pub modes: Vec<(String, String, String)>,
}

#[cfg(all(feature = "gui", windows))]
impl UpdateView {
    pub fn busy(&self) -> bool {
        self.state == "checking" || self.state == "downloading"
    }
}

#[cfg(all(feature = "gui", windows))]
pub fn view(profile_path: &Path) -> UpdateView {
    let cfg = Config::load(&config::settings_path(profile_path)).unwrap_or_default();
    let mode = UpdateMode::from_config(&cfg);
    let pending = staged_update(profile_path).filter(|s| is_newer(&s.version, CURRENT_VERSION));
    let s = effective_status(profile_path);
    let modes = [
        UpdateMode::Immediate,
        UpdateMode::Background,
        UpdateMode::OnExit,
        UpdateMode::NextLaunch,
    ]
    .iter()
    .map(|m| (m.as_str().to_string(), m.label().to_string(), m.description().to_string()))
    .collect();
    UpdateView {
        current_version: CURRENT_VERSION.to_string(),
        state: s.state,
        message: s.message,
        pending_version: pending.map(|p| p.version),
        last_checked: s.last_checked,
        auto_update: cfg.auto_update,
        update_mode: mode.as_str().to_string(),
        modes,
    }
}

pub fn format_status(profile_path: &Path) -> String {
    let cfg = Config::load(&config::settings_path(profile_path)).unwrap_or_default();
    let mode = UpdateMode::from_config(&cfg);
    let s = effective_status(profile_path);
    let mut out = String::new();
    out.push_str(&format!("Current version: v{}\n", CURRENT_VERSION));
    out.push_str(&format!("Update status  : {}\n", s.message));
    if let Some(v) = &s.latest_version {
        out.push_str(&format!("Latest version : v{}\n", v));
    }
    match staged_update(profile_path).filter(|p| is_newer(&p.version, CURRENT_VERSION)) {
        Some(p) => out.push_str(&format!("Staged update  : v{} (ready to install)\n", p.version)),
        None => out.push_str("Staged update  : none\n"),
    }
    if let Some(t) = s.last_checked {
        out.push_str(&format!("Last checked   : {}\n", features::format_age(features::now_unix(), t)));
    }
    out.push_str(&format!(
        "Automatic check: {}\n",
        if cfg.auto_update { "on" } else { "off" }
    ));
    out.push_str(&format!(
        "Install timing : {} ({})\n",
        mode.as_str(),
        mode.label()
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_release_json_and_selects_assets() {
        let json = r#"{
            "tag_name": "v0.6.1",
            "body": "Fixes \"things\" and\nnew updates \u2713",
            "assets": [
                {"name": "microphone-utilities-v0.6.1-windows-x64-tray.zip", "browser_download_url": "https://example.com/tray.zip"},
                {"name": "microphone-utilities-v0.6.1-windows-x64-lean.zip", "browser_download_url": "https://example.com/lean.zip"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.com/SHA256SUMS.txt"}
            ],
            "draft": false,
            "id": 12345
        }"#;
        let release = parse_release(json).unwrap();
        assert_eq!(release.version, "0.6.1");
        assert_eq!(release.tag, "v0.6.1");
        assert!(release.notes.contains("\"things\""));
        assert!(release.notes.contains('\u{2713}'));
        assert_eq!(release.assets.len(), 3);
        assert_eq!(
            select_update_asset(&release.assets).unwrap().name,
            "microphone-utilities-v0.6.1-windows-x64-tray.zip"
        );
        assert!(find_asset(&release.assets, "sha256sums.txt").is_some());
        assert!(parse_release("{\"tag_name\":\"not-a-version\"}").is_err());
        let mixed = vec![
            ReleaseAsset {
                name: "microphone-utilities-v1.2.3-windows-arm64-tray.zip".into(),
                url: "https://example.com/arm.zip".into(),
            },
            ReleaseAsset {
                name: "microphone-utilities-v1.2.3-windows-x64-tray.zip".into(),
                url: "https://example.com/x64.zip".into(),
            },
        ];
        assert_eq!(
            select_update_asset(&mixed).unwrap().name,
            "microphone-utilities-v1.2.3-windows-x64-tray.zip"
        );
        let single = vec![ReleaseAsset {
            name: "microphone-utilities-v1.2.4-windows-x64.zip".into(),
            url: "https://example.com/x64.zip".into(),
        }];
        assert_eq!(
            select_update_asset(&single).unwrap().name,
            "microphone-utilities-v1.2.4-windows-x64.zip"
        );
    }

    #[test]
    fn compares_semver_versions() {
        assert!(is_newer("0.6.1", "0.6.0"));
        assert!(is_newer("0.7.0", "0.6.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("0.6.0", "0.6.0-beta.1"));
        assert!(!is_newer("0.6.0", "0.6.0"));
        assert!(!is_newer("0.5.9", "0.6.0"));
        assert!(!is_newer("v0.5.0", "0.6.0"));
        assert!(!is_newer("garbage", "0.6.0"));
    }

    #[test]
    fn parses_checksums_and_waits_without_rejecting_blank_lines() {
        let hash = "A".repeat(64);
        let sums = format!("\n{}  update.zip\n{}  *microphone-utilities-v0.6.0-windows-x64-tray.zip\n", "b".repeat(64), hash);
        assert_eq!(
            sha256_for(&sums, "microphone-utilities-v0.6.0-windows-x64-tray.zip"),
            Some("a".repeat(64))
        );
        assert_eq!(sha256_for(&sums, "update.zip"), Some("b".repeat(64)));
        assert_eq!(sha256_for("not a checksum line", "update.zip"), None);
        assert_eq!(sha256_for(&format!("zz{}  x.zip", "0".repeat(62)), "x.zip"), None);
    }

    #[test]
    fn update_modes_round_trip_and_config_sanitizes() {
        for mode in [
            UpdateMode::Immediate,
            UpdateMode::Background,
            UpdateMode::OnExit,
            UpdateMode::NextLaunch,
        ] {
            assert_eq!(UpdateMode::parse(mode.as_str()), Some(mode));
        }
        assert_eq!(UpdateMode::parse("next_launch"), Some(UpdateMode::NextLaunch));
        assert_eq!(UpdateMode::parse("bogus"), None);
        let mut cfg = Config {
            update_mode: "bogus".to_string(),
            ..Config::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.update_mode, "next-launch");
        assert!(cfg.auto_update);
        let cfg = Config {
            update_mode: "on-exit".to_string(),
            auto_update: false,
            ..Config::default()
        };
        assert_eq!(UpdateMode::from_config(&cfg), UpdateMode::OnExit);
    }

    #[test]
    fn restart_args_strip_subcommand_and_quote_spaces() {
        let args = vec![
            "--mode".to_string(),
            "tray".to_string(),
            "update".to_string(),
            "install".to_string(),
            "--profile".to_string(),
            "C:\\My Profile\\profile.toml".to_string(),
        ];
        assert_eq!(
            restart_args_string(&args),
            "--mode tray --profile \"C:\\My Profile\\profile.toml\""
        );
        let run_args = vec![
            "run".to_string(),
            "--profile".to_string(),
            "desk.toml".to_string(),
            "--stats".to_string(),
        ];
        assert_eq!(restart_args_string(&run_args), "--profile desk.toml --stats");
        assert_eq!(
            restart_args_string(&["--profile".to_string(), "p.toml".to_string()]),
            "--profile p.toml"
        );
        assert_eq!(quote_win_arg("C:\\Program Files\\MU"), "\"C:\\Program Files\\MU\"");
        assert_eq!(quote_win_arg("plain"), "plain");
        assert_eq!(quote_win_arg(""), "\"\"");
        // A value that looks like a subcommand stays attached to its option.
        let profile_update = vec![
            "--profile".to_string(),
            "update".to_string(),
            "run".to_string(),
            "--stats".to_string(),
        ];
        assert_eq!(
            restart_args_string(&profile_update),
            "--profile update --stats"
        );
        let after_run = vec![
            "run".to_string(),
            "--profile".to_string(),
            "update".to_string(),
        ];
        assert_eq!(restart_args_string(&after_run), "--profile update");
    }

    #[test]
    fn status_json_and_staged_metadata_are_consistent() {
        let dir = std::env::temp_dir().join(format!("mu_update_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let profile = dir.join("profile.toml");
        let json = state_json(&profile);
        assert!(json.contains("\"current_version\""));
        assert!(json.contains("\"update_mode\":\"next-launch\""));
        assert!(json.contains("\"immediate\""));
        assert!(json.contains("\"on-exit\""));
        assert!(json.contains("\"next-launch\""));
        assert!(json.contains("\"pending_version\":null"));

        // A staged metadata file with no executable is ignored.
        let updates = updates_dir(&profile);
        std::fs::create_dir_all(&updates).unwrap();
        let staged = StagedUpdate {
            version: "99.0.0".to_string(),
            tag: "v99.0.0".to_string(),
            exe: "microphone-utilities.exe".to_string(),
            sha256: "0".repeat(64),
            downloaded_at: 1,
            kind: "exe".to_string(),
        };
        std::fs::write(pending_path(&profile), toml::to_string_pretty(&staged).unwrap()).unwrap();
        assert!(staged_update(&profile).is_none());
        std::fs::write(updates.join("microphone-utilities.exe"), b"MZ").unwrap();
        let read = staged_update(&profile).unwrap();
        assert_eq!(read.version, "99.0.0");
        assert!(has_newer_staged_update(&profile));
        assert!(state_json(&profile).contains("\"pending_version\":\"99.0.0\""));
        let test_hash = "a".repeat(64);
        let swap = build_swap_script(
            42,
            &updates.join("microphone-utilities.exe"),
            &test_hash,
            &dir.join("app.exe"),
            "--mode tray",
            "exe",
            &dir,
            &pending_path(&profile),
            &updates.join("apply-update.ps1"),
            true
        );
        assert!(swap.contains("Start-Process"));
        assert!(swap.contains("Get-FileHash"));
        assert!(swap.contains("checksum mismatch"));
        assert!(swap.contains(&test_hash));
        let script = build_swap_script(
            42,
            &updates.join("microphone-utilities.exe"),
            &test_hash,
            &dir.join("app.exe"),
            "--mode tray",
            "exe",
            &dir,
            &pending_path(&profile),
            &updates.join("apply-update.ps1"),
            false,
        );
        assert!(script.contains("apply-update.log"));
        assert!(script.contains("update swap failed"));
        assert!(script.contains("apply-update.lock"));
        assert!(!script.contains("Start-Process"));
        // Restart with no extra arguments must not pass an empty ArgumentList.
        let default_script = build_swap_script(
            42,
            &updates.join("microphone-utilities.exe"),
            &test_hash,
            &dir.join("app.exe"),
            "",
            "exe",
            &dir,
            &pending_path(&profile),
            &updates.join("apply-update.ps1"),
            true,
        );
        assert!(default_script.contains("Start-Process -FilePath $dst -WorkingDirectory"));
        assert!(!default_script.contains("-ArgumentList"));
        discard_pending(&profile);
        assert!(staged_update(&profile).is_none());
        // Versioned staged executables are removed too.
        std::fs::write(updates.join("microphone-utilities-v9.9.9-abcdef.exe"), b"MZ").unwrap();
        discard_pending(&profile);
        assert!(!updates.join("microphone-utilities-v9.9.9-abcdef.exe").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn msi_script_installs_with_windows_installer_and_popup() {
        let dir = std::env::temp_dir().join(format!("mu_msi_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let updates = dir.join("updates");
        std::fs::create_dir_all(&updates).unwrap();
        let profile = dir.join("profile.toml");
        let hash = "a".repeat(64);
        let script = build_swap_script(
            42,
            &updates.join("microphone-utilities-v1.2.3-abc.msi"),
            &hash,
            &dir.join("microphone-utilities.exe"),
            "",
            "msi",
            &dir,
            &pending_path(&profile),
            &updates.join("apply-update.ps1"),
            true,
        );
        assert!(script.contains("$kind = 'msi'"));
        let dst_pos = script.find("$dst = ").expect("script defines $dst");
        let wait_pos = script
            .find("Get-Process -Name $procName")
            .expect("script waits for app processes");
        let msi_pos = script.find("msiexec.exe").expect("script runs msiexec");
        assert!(
            dst_pos < wait_pos,
            "$dst must be assigned before the process-wait loop"
        );
        assert!(wait_pos < msi_pos, "wait for processes before msiexec");
        assert!(script.contains("$installArg = $installDir.TrimEnd("));
        assert!(script.contains(r#"INSTALLFOLDER="' + $installArg"#));
        assert!(script.contains("$installArg -match '^[A-Za-z]:$'"));
        // A failed MSI install must not delete the staged payload or pending file.
        let fail_branch = script
            .split("update install failed")
            .nth(1)
            .expect("failure branch exists");
        let fail_tail = fail_branch.split("} else {").next().unwrap_or(fail_branch);
        assert!(!fail_tail.contains("pending.json"));
        assert!(!fail_tail.contains("Remove-Item -LiteralPath $src"));
        assert!(script.contains("msiexec.exe"));
        assert!(script.contains("/passive"));
        assert!(script.contains("/norestart"));
        assert!(script.contains("INSTALLFOLDER="));
        assert!(script.contains("Get-Process -Name $procName"));
        assert!(script.contains("update install failed"));
        // MSI success removes the staged MSI and restarts the installed app.
        assert!(script.contains("Start-Process -FilePath $dst -WorkingDirectory"));
        // Portable scripts must not run msiexec.
        let portable = build_swap_script(
            42,
            &updates.join("microphone-utilities.exe"),
            &hash,
            &dir.join("microphone-utilities.exe"),
            "",
            "exe",
            &dir,
            &pending_path(&profile),
            &updates.join("apply-update.ps1"),
            false,
        );
        assert!(!portable.contains("msiexec.exe"));
        assert!(portable.contains("Copy-Item -LiteralPath $src -Destination $dst"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn selects_windows_x64_msi_asset() {
        let assets = vec![
            ReleaseAsset {
                name: "microphone-utilities-v1.2.3-windows-arm64.msi".into(),
                url: "https://example.com/arm.msi".into(),
            },
            ReleaseAsset {
                name: "microphone-utilities-v1.2.3-windows-x64.msi".into(),
                url: "https://example.com/x64.msi".into(),
            },
        ];
        assert_eq!(
            select_msi_asset(&assets).unwrap().name,
            "microphone-utilities-v1.2.3-windows-x64.msi"
        );
        assert!(select_msi_asset(&[ReleaseAsset {
            name: "microphone-utilities-v1.2.3-windows-x64-tray.zip".into(),
            url: "https://example.com/x.zip".into(),
        }])
        .is_none());
    }

    #[test]
    fn msi_staged_kind_round_trips_and_discards() {
        let dir = std::env::temp_dir().join(format!("mu_msi_stage_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let profile = dir.join("profile.toml");
        let updates = updates_dir(&profile);
        std::fs::create_dir_all(&updates).unwrap();
        let name = "microphone-utilities-v1.2.3-abc.msi";
        std::fs::write(updates.join(name), b"MSI").unwrap();
        let staged = StagedUpdate {
            version: "1.2.3".to_string(),
            tag: "v1.2.3".to_string(),
            exe: name.to_string(),
            sha256: "a".repeat(64),
            downloaded_at: 1,
            kind: "msi".to_string(),
        };
        std::fs::write(pending_path(&profile), toml::to_string_pretty(&staged).unwrap()).unwrap();
        let read = staged_update(&profile).unwrap();
        assert!(read.is_msi());
        assert!(staged_update(&profile).is_some());
        discard_pending(&profile);
        assert!(staged_update(&profile).is_none());
        assert!(!updates.join(name).exists());
        // Older staged metadata without a kind field defaults to the exe swap,
        // unless the staged file name itself is an MSI.
        let legacy = StagedUpdate {
            version: "1.2.3".to_string(),
            tag: "v1.2.3".to_string(),
            exe: "microphone-utilities-v1.2.3-abc.exe".to_string(),
            sha256: "a".repeat(64),
            downloaded_at: 1,
            kind: String::new(),
        };
        assert!(!legacy.is_msi());
        let legacy_msi = StagedUpdate {
            exe: name.to_string(),
            ..legacy
        };
        assert!(legacy_msi.is_msi());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
