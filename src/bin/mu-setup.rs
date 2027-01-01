//! Windows self-extracting setup executable for Microphone Utilities.
//!
//! The compiled stub is post-processed at release time by appending a payload
//! bundle plus a 24-byte footer (bundle length, CRC32, magic). At runtime the
//! setup program reads its own executable, verifies the bundle CRC, extracts
//! `microphone-utilities.exe`, `README.md`, and `LICENSE` into a per-user
//! install directory, creates shortcuts/uninstall metadata, and optionally
//! enables the hidden logon auto-start entry.

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use anyhow::{anyhow, bail, Context, Result};
use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const BUNDLE_MAGIC: &[u8; 8] = b"MUPK0001";
const FOOTER_MAGIC: &[u8; 8] = b"MUSETUP1";
const FOOTER_LEN: usize = 24;
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Microphone Utilities";
const RUN_VALUE: &str = "Microphone Utilities";
const INSTALL_MARKER: &str = ".mu-install";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
struct PayloadEntry {
    name: String,
    data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupMode {
    Off,
    Core,
    Tray,
}

impl StartupMode {
    fn label(self) -> &'static str {
        match self {
            StartupMode::Off => "off",
            StartupMode::Core => "core only (no tray icon)",
            StartupMode::Tray => "core with tray icon",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().replace('_', "-").as_str() {
            "off" | "none" | "disabled" => Some(StartupMode::Off),
            "core" | "core-only" | "background" => Some(StartupMode::Core),
            "tray" | "core-tray" | "core-with-tray" => Some(StartupMode::Tray),
            _ => None,
        }
    }
}

#[derive(Debug, Default, PartialEq)]
struct Options {
    silent: bool,
    dir: Option<PathBuf>,
    startup: Option<StartupMode>,
    desktop: Option<bool>,
    start_menu: Option<bool>,
    no_add_remove: bool,
    no_ui: bool,
    help: bool,
}

fn parse_bundle(bundle: &[u8]) -> Result<Vec<PayloadEntry>> {
    if bundle.len() < 12 || &bundle[0..8] != BUNDLE_MAGIC {
        bail!("invalid setup payload header");
    }
    let count = u32::from_le_bytes(bundle[8..12].try_into().unwrap()) as usize;
    if count > 1024 {
        bail!("setup payload has an unreasonable entry count ({})", count);
    }
    let mut off = 12usize;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        if off + 4 > bundle.len() {
            bail!("truncated setup payload entry name length");
        }
        let name_len = u32::from_le_bytes(bundle[off..off + 4].try_into().unwrap()) as usize;
        off += 4;
        if name_len == 0 || name_len > 1024 || off + name_len > bundle.len() {
            bail!("invalid setup payload entry name");
        }
        let name = std::str::from_utf8(&bundle[off..off + name_len])
            .context("setup payload entry name is not UTF-8")?
            .to_string();
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            bail!("unsafe setup payload entry name: {name}");
        }
        off += name_len;
        if off + 8 > bundle.len() {
            bail!("truncated setup payload entry data length for {name}");
        }
        let data_len = u64::from_le_bytes(bundle[off..off + 8].try_into().unwrap()) as usize;
        off += 8;
        if data_len > bundle.len().saturating_sub(off) {
            bail!("truncated setup payload data for {name}");
        }
        let data = bundle[off..off + data_len].to_vec();
        off += data_len;
        entries.push(PayloadEntry { name, data });
    }
    if off != bundle.len() {
        bail!("setup payload has {} trailing bytes", bundle.len() - off);
    }
    Ok(entries)
}

fn extract_payload_from_bytes(bytes: &[u8]) -> Result<Vec<PayloadEntry>> {
    if bytes.len() < FOOTER_LEN {
        bail!(
            "no embedded setup payload found; build the release installer by appending a payload to this stub"
        );
    }
    let footer = &bytes[bytes.len() - FOOTER_LEN..];
    if &footer[16..24] != FOOTER_MAGIC {
        bail!(
            "no embedded setup payload found in this executable; use the packaged setup EXE or append a payload bundle"
        );
    }
    let bundle_len = u64::from_le_bytes(footer[0..8].try_into().unwrap()) as usize;
    let expected_crc = u32::from_le_bytes(footer[8..12].try_into().unwrap());
    let payload_end = bytes.len() - FOOTER_LEN;
    let payload_start = payload_end
        .checked_sub(bundle_len)
        .ok_or_else(|| anyhow!("embedded setup payload length is invalid"))?;
    let bundle = &bytes[payload_start..payload_end];
    let actual_crc = crc32fast::hash(bundle);
    if actual_crc != expected_crc {
        bail!(
            "embedded setup payload checksum mismatch (expected {:08x}, got {:08x})",
            expected_crc,
            actual_crc
        );
    }
    parse_bundle(bundle)
}

fn read_embedded_payload() -> Result<Vec<PayloadEntry>> {
    let exe = std::env::current_exe().context("failed to locate setup executable")?;
    let bytes = std::fs::read(&exe)
        .with_context(|| format!("failed to read setup executable {}", exe.display()))?;
    extract_payload_from_bytes(&bytes)
}

fn usage() -> &'static str {
    r#"Microphone Utilities Setup

Usage: microphone-utilities-setup.exe [options]

Options:
  /S, --silent                       Install without prompts (Start Menu shortcut on;
                                     no auto-start and no Desktop shortcut)
  /DIR=<path>, /D=<path>, --dir <path>
                                     Install directory (default: the existing setup
                                     install folder, else
                                     %LOCALAPPDATA%\Programs\Microphone Utilities)
  /NOUI, --no-ui                     Use console prompts instead of the graphical
                                     setup window
  /AUTOSTART, --autostart            Start only the background core at logon
                                     (no window, no tray icon)
  /AUTOSTART_TRAY, --autostart-tray  Start the core with a tray icon at logon (no window)
  /STARTUP=<off|core|tray>, --startup <mode>
                                     Choose the logon startup mode
  /NOAUTOSTART                       Do not enable auto-start (silent default)
  /DESKTOP, --desktop                Create a Desktop shortcut
  /NODESKTOP                         Do not create a Desktop shortcut (silent default)
  /STARTMENU, --start-menu           Create a Start Menu shortcut (interactive default)
  /NOSTARTMENU, --no-start-menu      Skip the Start Menu shortcut
  /NOADDREMOVE                       Do not register in Apps & Features
  /?, --help, -h                     Show this help"#
}

fn parse_args(args: &[String]) -> Result<Options> {
    let mut o = Options::default();
    let mut i = 0usize;
    while i < args.len() {
        let raw = &args[i];
        let lower = raw.to_lowercase();
        let take_next = |i: &mut usize, flag: &str| -> Result<String> {
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| anyhow!("missing value for {}", flag))
        };
        match lower.as_str() {
            "/s" | "-s" | "--silent" => o.silent = true,
            "/?" | "/help" | "-h" | "--help" => o.help = true,
            "/autostart" | "--autostart" => o.startup = Some(StartupMode::Core),
            "/autostart_tray" | "--autostart-tray" | "/autostart-tray" | "--autostart_tray" => {
                o.startup = Some(StartupMode::Tray)
            }
            "/noautostart" | "--no-autostart" => o.startup = Some(StartupMode::Off),
            "/startup" | "--startup" => {
                let v = take_next(&mut i, raw)?;
                o.startup = Some(StartupMode::parse(&v).ok_or_else(|| {
                    anyhow!("invalid startup mode '{}'; use off, core, or tray", v)
                })?);
            }
            _ if lower.starts_with("/startup=") || lower.starts_with("--startup=") => {
                let (_, v) = raw.split_once('=').unwrap();
                o.startup = Some(StartupMode::parse(v).ok_or_else(|| {
                    anyhow!("invalid startup mode '{}'; use off, core, or tray", v)
                })?);
            }
            "/desktop" | "--desktop" => o.desktop = Some(true),
            "/nodesktop" | "--no-desktop" => o.desktop = Some(false),
            "/startmenu" | "--start-menu" => o.start_menu = Some(true),
            "/nostartmenu" | "--no-start-menu" => o.start_menu = Some(false),
            "/noaddremove" | "--no-add-remove" => o.no_add_remove = true,
            "/noui" | "--no-ui" => o.no_ui = true,
            "/dir" | "--dir" | "/d" => {
                let v = take_next(&mut i, raw)?;
                let v = v.trim().trim_matches('"');
                if v.is_empty() {
                    bail!("install directory cannot be empty");
                }
                o.dir = Some(PathBuf::from(v));
            }
            _ if lower.starts_with("--dir=") || lower.starts_with("/dir=") || lower.starts_with("/d=") => {
                let (_, v) = raw.split_once('=').unwrap();
                let v = v.trim().trim_matches('"');
                if v.is_empty() {
                    bail!("install directory cannot be empty");
                }
                o.dir = Some(PathBuf::from(v));
            }
            _ => bail!("unknown option '{}'; use --help for usage", raw),
        }
        i += 1;
    }
    Ok(o)
}

fn prompt_yes_no(prompt: &str, default_yes: bool) -> bool {
    print!(
        "{} [{}]: ",
        prompt,
        if default_yes { "Y/n" } else { "y/N" }
    );
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().read_line(&mut line).is_err() {
        return default_yes;
    }
    match line.trim().to_lowercase().as_str() {
        "y" | "yes" => true,
        "n" | "no" => false,
        _ => default_yes,
    }
}

fn default_install_dir() -> Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .map(|p| p.join("AppData").join("Local"))
        })
        .ok_or_else(|| anyhow!("could not resolve LOCALAPPDATA; pass --dir <PATH>"))?;
    Ok(local.join("Programs").join("Microphone Utilities"))
}

fn hidden_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

#[cfg(windows)]
fn show_message(title: &str, text: &str, is_error: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let body = wide(text);
    let caption = wide(title);
    let icon = if is_error { MB_ICONERROR } else { MB_ICONINFORMATION };
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            caption.as_ptr(),
            MB_OK | icon,
        );
    }
}

fn run_hidden(program: &str, args: &[String]) -> Result<(bool, String, String)> {
    let out = hidden_command(program)
        .args(args)
        .output()
        .with_context(|| format!("failed to run {}", program))?;
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    ))
}

fn write_install_file(dest: &Path, data: &[u8]) -> Result<()> {
    let tmp = dest.with_file_name(format!(
        "{}.setup-tmp",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    let _ = std::fs::remove_file(&tmp);
    std::fs::write(&tmp, data)
        .with_context(|| format!("failed to write temporary file {}", tmp.display()))?;
    if dest.exists() {
        if let Err(e) = std::fs::remove_file(dest) {
            let _ = std::fs::remove_file(&tmp);
            return Err(anyhow!(
                "could not replace {} ({e}); close the Microphone Utilities window and tray icon, stop the processor, and try again",
                dest.display()
            ));
        }
    }
    if let Err(e) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(anyhow!(
            "failed to install {}: {e}; close the Microphone Utilities window and tray icon, stop the processor, and try again",
            dest.display()
        ));
    }
    Ok(())
}

fn ps_escape(s: &str) -> String {
    s.replace('\'', "''")
}

fn create_shortcut(folder_kind: &str, exe: &Path, args: &str, workdir: &Path) -> Result<()> {
    let exe_s = ps_escape(&exe.to_string_lossy());
    let work_s = ps_escape(&workdir.to_string_lossy());
    let args_s = ps_escape(args);
    let script = format!(
        "$lnk = Join-Path ([Environment]::GetFolderPath('{folder_kind}')) 'Microphone Utilities.lnk'; \
         $ws = New-Object -ComObject WScript.Shell; \
         $s = $ws.CreateShortcut($lnk); \
         $s.TargetPath = '{exe_s}'; \
         $s.Arguments = '{args_s}'; \
         $s.WorkingDirectory = '{work_s}'; \
         $s.Description = 'Microphone Utilities'; \
         $s.IconLocation = '{exe_s},0'; \
         $s.Save()"
    );
    let (ok, out, err) = run_hidden(
        "powershell",
        &[
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-Command".into(),
            script,
        ],
    )?;
    if !ok {
        bail!(
            "failed to create {folder_kind} shortcut: {} {}",
            out.trim(),
            err.trim()
        );
    }
    Ok(())
}

fn reg_add(key: &str, value: &str, kind: &str, data: &str) -> Result<()> {
    let (ok, out, err) = run_hidden(
        "reg",
        &[
            "add".into(),
            key.into(),
            "/v".into(),
            value.into(),
            "/t".into(),
            kind.into(),
            "/d".into(),
            data.into(),
            "/f".into(),
        ],
    )?;
    if !ok {
        bail!(
            "reg add failed for {} / {}: {} {}",
            key,
            value,
            out.trim(),
            err.trim()
        );
    }
    Ok(())
}

fn read_install_marker(install_dir: &Path) -> Option<String> {
    std::fs::read_to_string(install_dir.join(INSTALL_MARKER))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Parse the `InstallLocation` value from `reg query` output. The value can
/// contain spaces, so only the leading value name and type are split off.
fn parse_reg_install_location(output: &str) -> Option<PathBuf> {
    for line in output.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("InstallLocation") else {
            continue;
        };
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim_start();
        let Some(after_type) = rest.strip_prefix("REG_SZ") else {
            continue;
        };
        if !after_type.starts_with(char::is_whitespace) {
            continue;
        }
        let value = after_type.trim().trim_matches('"');
        if !value.is_empty() {
            return Some(PathBuf::from(value));
        }
    }
    None
}

/// Folder of an existing setup (not MSI) install from Apps & Features, so an
/// upgrade or reinstall updates that folder instead of creating a second copy.
#[cfg(windows)]
fn existing_setup_install_dir() -> Option<PathBuf> {
    let (ok, out, _) = run_hidden(
        "reg",
        &[
            "query".into(),
            UNINSTALL_KEY.into(),
            "/v".into(),
            "InstallLocation".into(),
        ],
    )
    .ok()?;
    if !ok {
        return None;
    }
    let dir = parse_reg_install_location(&out)?;
    if !dir.is_absolute() || !dir.is_dir() {
        return None;
    }
    match read_install_marker(&dir) {
        Some(marker) if marker != "msi" => Some(dir),
        _ => None,
    }
}

#[cfg(not(windows))]
fn existing_setup_install_dir() -> Option<PathBuf> {
    None
}

/// Marker written by this setup run. The version is followed by a unique
/// nonce so an old asynchronous uninstall cleanup cannot delete a fresh
/// reinstall of the same version.
fn install_marker_value(version: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{version}#{}-{nanos}", std::process::id())
}

fn remove_shortcut_if_owned(folder_kind: &str, exe: &Path) -> Result<()> {
    let exe_s = ps_escape(&exe.to_string_lossy());
    let script = format!(
        "$lnk = Join-Path ([Environment]::GetFolderPath('{folder_kind}')) 'Microphone Utilities.lnk'; \
         if (Test-Path -LiteralPath $lnk) {{ \
           $ws = New-Object -ComObject WScript.Shell; \
           $s = $ws.CreateShortcut($lnk); \
           if ($s.TargetPath -ieq '{exe_s}') {{ Remove-Item -LiteralPath $lnk -Force }} \
         }}"
    );
    let (ok, out, err) = run_hidden(
        "powershell",
        &[
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-Command".into(),
            script,
        ],
    )?;
    if !ok {
        bail!(
            "failed to remove the {folder_kind} shortcut: {} {}",
            out.trim(),
            err.trim()
        );
    }
    Ok(())
}

/// Remove a previous setup installation's logon auto-start entry (HKCU Run
/// value + hidden launcher). Used when a reinstall chooses "Off".
fn remove_autostart(exe: &Path) -> Result<()> {
    let (ok, out, err) = run_hidden(
        &exe.to_string_lossy(),
        &["--uninstall-autostart".to_string()],
    )?;
    if !ok {
        bail!("auto-start removal failed: {} {}", out.trim(), err.trim());
    }
    Ok(())
}

fn reg_delete_key(key: &str) {
    let _ = run_hidden("reg", &["delete".into(), key.into(), "/f".into()]);
}

#[derive(Debug, Clone, PartialEq)]
struct WizardResult {
    cancelled: bool,
    dir: Option<PathBuf>,
    startup: StartupMode,
    desktop: bool,
    start_menu: bool,
}

fn wizard_script(
    default_dir: &Path,
    initial_dir: &Path,
    startup: StartupMode,
    desktop: bool,
    start_menu: bool,
    setup_icon_path: &Path,
    upgrading: bool,
) -> String {
    let script = r#"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
$default_install = __DEFAULT_DIR__
$setupIconPath = __SETUP_ICON__
$setupIcon = $null
$script:result = $null
$bodyColor = [System.Drawing.Color]::FromArgb(245, 246, 250)
$cardColor = [System.Drawing.Color]::White
$inkColor = [System.Drawing.Color]::FromArgb(17, 24, 39)
$mutedColor = [System.Drawing.Color]::FromArgb(91, 100, 117)
$accentColor = [System.Drawing.Color]::FromArgb(79, 70, 229)
$borderColor = [System.Drawing.Color]::FromArgb(211, 217, 230)
$errorColor = [System.Drawing.Color]::FromArgb(180, 35, 35)

function Initialize-FlatButton($button, [bool]$primary) {
  $button.FlatStyle = [System.Windows.Forms.FlatStyle]::Flat
  $button.FlatAppearance.BorderSize = 1
  $button.Cursor = [System.Windows.Forms.Cursors]::Hand
  if ($primary) {
    $button.BackColor = $accentColor
    $button.ForeColor = [System.Drawing.Color]::White
    $button.FlatAppearance.BorderColor = $accentColor
    $button.FlatAppearance.MouseOverBackColor = [System.Drawing.Color]::FromArgb(67, 56, 202)
    $button.FlatAppearance.MouseDownBackColor = [System.Drawing.Color]::FromArgb(55, 48, 163)
    $button.Font = New-Object System.Drawing.Font('Segoe UI', 10, [System.Drawing.FontStyle]::Bold)
  } else {
    $button.BackColor = [System.Drawing.Color]::White
    $button.ForeColor = $inkColor
    $button.FlatAppearance.BorderColor = $borderColor
    $button.FlatAppearance.MouseOverBackColor = [System.Drawing.Color]::FromArgb(238, 240, 250)
    $button.FlatAppearance.MouseDownBackColor = [System.Drawing.Color]::FromArgb(226, 231, 245)
    $button.Font = New-Object System.Drawing.Font('Segoe UI', 9.5)
  }
}

function Show-NewFolderDialog([string]$base) {
  $dlg = New-Object System.Windows.Forms.Form
  $dlg.Text = 'New folder'
  $dlg.StartPosition = 'CenterParent'
  $dlg.ClientSize = New-Object System.Drawing.Size(420, 158)
  $dlg.FormBorderStyle = 'FixedDialog'
  $dlg.MaximizeBox = $false
  $dlg.MinimizeBox = $false
  $dlg.BackColor = $bodyColor
  $dlg.Font = New-Object System.Drawing.Font('Segoe UI', 10)
  try {
    if (Test-Path -LiteralPath $setupIconPath) {
      $dlg.Icon = [System.Drawing.Icon]::ExtractAssociatedIcon($setupIconPath)
    }
  } catch {}
  $label = New-Object System.Windows.Forms.Label
  $label.Text = 'Folder name (created inside the selected folder):'
  $label.ForeColor = $inkColor
  $label.Location = New-Object System.Drawing.Point(20, 18)
  $label.AutoSize = $true
  $dlg.Controls.Add($label)
  $box = New-Object System.Windows.Forms.TextBox
  $box.Location = New-Object System.Drawing.Point(20, 48)
  $box.Size = New-Object System.Drawing.Size(380, 27)
  $box.BorderStyle = [System.Windows.Forms.BorderStyle]::FixedSingle
  $dlg.Controls.Add($box)
  $ok = New-Object System.Windows.Forms.Button
  $ok.Text = 'Create'
  $ok.Location = New-Object System.Drawing.Point(226, 98)
  $ok.Size = New-Object System.Drawing.Size(88, 34)
  $ok.DialogResult = [System.Windows.Forms.DialogResult]::OK
  Initialize-FlatButton $ok $true
  $dlg.Controls.Add($ok)
  $cancel = New-Object System.Windows.Forms.Button
  $cancel.Text = 'Cancel'
  $cancel.Location = New-Object System.Drawing.Point(322, 98)
  $cancel.Size = New-Object System.Drawing.Size(78, 34)
  $cancel.DialogResult = [System.Windows.Forms.DialogResult]::Cancel
  Initialize-FlatButton $cancel $false
  $dlg.Controls.Add($cancel)
  $dlg.AcceptButton = $ok
  $dlg.CancelButton = $cancel
  if ($dlg.ShowDialog($form) -eq [System.Windows.Forms.DialogResult]::OK) {
    return $box.Text.Trim()
  }
  return $null
}

$form = New-Object System.Windows.Forms.Form
$form.Text = 'Microphone Utilities v__VERSION__ Setup'
try {
  if (Test-Path -LiteralPath $setupIconPath) {
    $setupIcon = [System.Drawing.Icon]::ExtractAssociatedIcon($setupIconPath)
    if ($setupIcon) { $form.Icon = $setupIcon }
  }
} catch {}
$form.StartPosition = 'CenterScreen'
$form.AutoScaleMode = [System.Windows.Forms.AutoScaleMode]::Dpi
$form.AutoScaleDimensions = New-Object System.Drawing.SizeF(96, 96)
$form.ClientSize = New-Object System.Drawing.Size(684, 608)
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.MinimizeBox = $false
$form.BackColor = $bodyColor
$form.Font = New-Object System.Drawing.Font('Segoe UI', 10)

$header = New-Object System.Windows.Forms.Panel
$header.Location = New-Object System.Drawing.Point(0, 0)
$header.Size = New-Object System.Drawing.Size(684, 96)
$header.BackColor = [System.Drawing.Color]::FromArgb(20, 24, 40)
$form.Controls.Add($header)

$logoBox = New-Object System.Windows.Forms.PictureBox
$logoBox.Location = New-Object System.Drawing.Point(24, 24)
$logoBox.Size = New-Object System.Drawing.Size(48, 48)
$logoBox.SizeMode = [System.Windows.Forms.PictureBoxSizeMode]::Zoom
$logoBox.BackColor = [System.Drawing.Color]::Transparent
try {
  if ($setupIcon) { $logoBox.Image = $setupIcon.ToBitmap() }
} catch {}
$header.Controls.Add($logoBox)

$accentBar = New-Object System.Windows.Forms.Panel
$accentBar.Location = New-Object System.Drawing.Point(84, 24)
$accentBar.Size = New-Object System.Drawing.Size(5, 48)
$accentBar.BackColor = [System.Drawing.Color]::FromArgb(129, 140, 248)
$header.Controls.Add($accentBar)

$title = New-Object System.Windows.Forms.Label
$title.Text = 'Microphone Utilities'
$title.Font = New-Object System.Drawing.Font('Segoe UI', 19, [System.Drawing.FontStyle]::Bold)
$title.ForeColor = [System.Drawing.Color]::White
$title.Location = New-Object System.Drawing.Point(98, 18)
$title.AutoSize = $true
$header.Controls.Add($title)

$subtitle = New-Object System.Windows.Forms.Label
$subtitle.Text = 'Setup  |  Version __VERSION__'
$subtitle.Font = New-Object System.Drawing.Font('Segoe UI', 10)
$subtitle.ForeColor = [System.Drawing.Color]::FromArgb(166, 176, 204)
$subtitle.Location = New-Object System.Drawing.Point(100, 55)
$subtitle.AutoSize = $true
$header.Controls.Add($subtitle)

$badge = New-Object System.Windows.Forms.Label
$badge.Text = 'Per-user install  -  no admin needed'
$badge.Font = New-Object System.Drawing.Font('Segoe UI', 9)
$badge.ForeColor = [System.Drawing.Color]::FromArgb(166, 176, 204)
$badge.Location = New-Object System.Drawing.Point(430, 40)
$badge.Size = New-Object System.Drawing.Size(228, 22)
$badge.TextAlign = [System.Drawing.ContentAlignment]::MiddleRight
$header.Controls.Add($badge)

$installCard = New-Object System.Windows.Forms.Panel
$installCard.Location = New-Object System.Drawing.Point(24, 112)
$installCard.Size = New-Object System.Drawing.Size(636, 160)
$installCard.BackColor = $cardColor
$form.Controls.Add($installCard)

$pathLabel = New-Object System.Windows.Forms.Label
$pathLabel.Text = 'Install location'
$pathLabel.Font = New-Object System.Drawing.Font('Segoe UI', 11, [System.Drawing.FontStyle]::Bold)
$pathLabel.ForeColor = $inkColor
$pathLabel.Location = New-Object System.Drawing.Point(20, 14)
$pathLabel.AutoSize = $true
$installCard.Controls.Add($pathLabel)

$desc = New-Object System.Windows.Forms.Label
$desc.Text = __DESC__
$desc.ForeColor = $mutedColor
$desc.Location = New-Object System.Drawing.Point(20, 38)
$desc.AutoSize = $true
$installCard.Controls.Add($desc)

$pathBox = New-Object System.Windows.Forms.TextBox
$pathBox.Location = New-Object System.Drawing.Point(20, 66)
$pathBox.Size = New-Object System.Drawing.Size(440, 28)
$pathBox.Text = __INITIAL_DIR__
$pathBox.BorderStyle = [System.Windows.Forms.BorderStyle]::FixedSingle
$installCard.Controls.Add($pathBox)

$browse = New-Object System.Windows.Forms.Button
$browse.Text = 'Browse...'
$browse.Location = New-Object System.Drawing.Point(474, 64)
$browse.Size = New-Object System.Drawing.Size(142, 32)
Initialize-FlatButton $browse $false
$browse.BackColor = $bodyColor
$installCard.Controls.Add($browse)

$newFolder = New-Object System.Windows.Forms.Button
$newFolder.Text = 'New folder...'
$newFolder.Location = New-Object System.Drawing.Point(474, 102)
$newFolder.Size = New-Object System.Drawing.Size(142, 30)
Initialize-FlatButton $newFolder $false
$newFolder.BackColor = $bodyColor
$installCard.Controls.Add($newFolder)

$hint = New-Object System.Windows.Forms.Label
$hint.Text = 'Browse opens the folder picker. New folder... creates a subfolder here and selects it.'
$hint.ForeColor = $mutedColor
$hint.Font = New-Object System.Drawing.Font('Segoe UI', 9)
$hint.Location = New-Object System.Drawing.Point(20, 112)
$hint.Size = New-Object System.Drawing.Size(430, 32)
$installCard.Controls.Add($hint)

$pathError = New-Object System.Windows.Forms.Label
$pathError.ForeColor = $errorColor
$pathError.Font = New-Object System.Drawing.Font('Segoe UI', 9)
$pathError.Location = New-Object System.Drawing.Point(20, 108)
$pathError.Size = New-Object System.Drawing.Size(430, 38)
$pathError.Visible = $false
$installCard.Controls.Add($pathError)

$optionsCard = New-Object System.Windows.Forms.Panel
$optionsCard.Location = New-Object System.Drawing.Point(24, 284)
$optionsCard.Size = New-Object System.Drawing.Size(636, 74)
$optionsCard.BackColor = $cardColor
$form.Controls.Add($optionsCard)

$optionsLabel = New-Object System.Windows.Forms.Label
$optionsLabel.Text = 'Shortcuts'
$optionsLabel.Font = New-Object System.Drawing.Font('Segoe UI', 11, [System.Drawing.FontStyle]::Bold)
$optionsLabel.ForeColor = $inkColor
$optionsLabel.Location = New-Object System.Drawing.Point(20, 10)
$optionsLabel.AutoSize = $true
$optionsCard.Controls.Add($optionsLabel)

$deskBox = New-Object System.Windows.Forms.CheckBox
$deskBox.Text = 'Desktop shortcut'
$deskBox.Location = New-Object System.Drawing.Point(20, 38)
$deskBox.AutoSize = $true
$deskBox.FlatStyle = [System.Windows.Forms.FlatStyle]::Flat
$deskBox.ForeColor = $inkColor
$deskBox.Checked = __DESKTOP__
$optionsCard.Controls.Add($deskBox)

$startBox = New-Object System.Windows.Forms.CheckBox
$startBox.Text = 'Start Menu shortcut'
$startBox.Location = New-Object System.Drawing.Point(240, 38)
$startBox.AutoSize = $true
$startBox.FlatStyle = [System.Windows.Forms.FlatStyle]::Flat
$startBox.ForeColor = $inkColor
$startBox.Checked = __STARTMENU__
$optionsCard.Controls.Add($startBox)

$startupCard = New-Object System.Windows.Forms.Panel
$startupCard.Location = New-Object System.Drawing.Point(24, 370)
$startupCard.Size = New-Object System.Drawing.Size(636, 156)
$startupCard.BackColor = $cardColor
$form.Controls.Add($startupCard)

$startupLabel = New-Object System.Windows.Forms.Label
$startupLabel.Text = 'Start with Windows'
$startupLabel.Font = New-Object System.Drawing.Font('Segoe UI', 11, [System.Drawing.FontStyle]::Bold)
$startupLabel.ForeColor = $inkColor
$startupLabel.Location = New-Object System.Drawing.Point(20, 12)
$startupLabel.AutoSize = $true
$startupCard.Controls.Add($startupLabel)

$startupHint = New-Object System.Windows.Forms.Label
$startupHint.Text = 'Runs in the background when you sign in to Windows. No app window opens.'
$startupHint.ForeColor = $mutedColor
$startupHint.Font = New-Object System.Drawing.Font('Segoe UI', 9)
$startupHint.Location = New-Object System.Drawing.Point(20, 36)
$startupHint.AutoSize = $true
$startupCard.Controls.Add($startupHint)

$startOff = New-Object System.Windows.Forms.RadioButton
$startOff.Text = 'Off - do not start at sign-in'
$startOff.Location = New-Object System.Drawing.Point(20, 62)
$startOff.AutoSize = $true
$startOff.FlatStyle = [System.Windows.Forms.FlatStyle]::Flat
$startOff.ForeColor = $inkColor
$startOff.Checked = __START_OFF__
$startupCard.Controls.Add($startOff)

$startCore = New-Object System.Windows.Forms.RadioButton
$startCore.Text = 'Core only - background, no tray icon'
$startCore.Location = New-Object System.Drawing.Point(20, 88)
$startCore.AutoSize = $true
$startCore.FlatStyle = [System.Windows.Forms.FlatStyle]::Flat
$startCore.ForeColor = $inkColor
$startCore.Checked = __START_CORE__
$startupCard.Controls.Add($startCore)

$startTray = New-Object System.Windows.Forms.RadioButton
$startTray.Text = 'Core with tray icon - background, quick tray controls'
$startTray.Location = New-Object System.Drawing.Point(20, 114)
$startTray.AutoSize = $true
$startTray.FlatStyle = [System.Windows.Forms.FlatStyle]::Flat
$startTray.ForeColor = $inkColor
$startTray.Checked = __START_TRAY__
$startupCard.Controls.Add($startTray)

$footerNote = New-Object System.Windows.Forms.Label
$footerNote.Text = 'Your voice profile and settings are kept separately when you uninstall.'
$footerNote.ForeColor = $mutedColor
$footerNote.Font = New-Object System.Drawing.Font('Segoe UI', 8.75)
$footerNote.Location = New-Object System.Drawing.Point(26, 560)
$footerNote.AutoSize = $true
$form.Controls.Add($footerNote)

$cancelBtn = New-Object System.Windows.Forms.Button
$cancelBtn.Text = 'Cancel'
$cancelBtn.Location = New-Object System.Drawing.Point(438, 552)
$cancelBtn.Size = New-Object System.Drawing.Size(96, 38)
$cancelBtn.DialogResult = [System.Windows.Forms.DialogResult]::Cancel
Initialize-FlatButton $cancelBtn $false
$form.Controls.Add($cancelBtn)

$installBtn = New-Object System.Windows.Forms.Button
$installBtn.Text = 'Install'
$installBtn.Location = New-Object System.Drawing.Point(544, 552)
$installBtn.Size = New-Object System.Drawing.Size(114, 38)
Initialize-FlatButton $installBtn $true
$form.Controls.Add($installBtn)
$form.AcceptButton = $installBtn
$form.CancelButton = $cancelBtn

$browse.Add_Click({
  $dlg = New-Object System.Windows.Forms.FolderBrowserDialog
  $dlg.Description = 'Choose the folder where Microphone Utilities will be installed. Use New Folder to create a folder.'
  $dlg.ShowNewFolderButton = $true
  $current = $pathBox.Text.Trim()
  if ($current -and (Test-Path -LiteralPath $current -PathType Container)) {
    $dlg.SelectedPath = $current
  } elseif (Test-Path -LiteralPath $default_install -PathType Container) {
    $dlg.SelectedPath = $default_install
  } else {
    $dlg.SelectedPath = [Environment]::GetFolderPath('LocalApplicationData')
  }
  if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    $pathBox.Text = $dlg.SelectedPath
  }
})

$newFolder.Add_Click({
  $base = $pathBox.Text.Trim().Trim('"')
  if (-not $base) { $base = $default_install }
  try {
    if (-not [System.IO.Path]::IsPathRooted($base)) {
      [System.Windows.Forms.MessageBox]::Show('Enter a full path such as C:\Users\You\AppData\Local\Programs\Microphone Utilities.', 'Microphone Utilities Setup') | Out-Null
      return
    }
    $base = [System.IO.Path]::GetFullPath($base)
  } catch {
    [System.Windows.Forms.MessageBox]::Show("Could not open the current folder:`n$($_.Exception.Message)", 'Microphone Utilities Setup') | Out-Null
    return
  }
  $name = Show-NewFolderDialog $base
  if (-not $name) { return }
  $name = $name.Trim()
  if (-not $name -or $name.IndexOfAny([System.IO.Path]::GetInvalidFileNameChars()) -ge 0 -or $name -eq '.' -or $name -eq '..' -or $name.EndsWith('.') -or $name.EndsWith(' ')) {
    [System.Windows.Forms.MessageBox]::Show('Enter a valid folder name (no \ / : * ? " < > | characters, and no trailing dot or space).', 'Microphone Utilities Setup') | Out-Null
    return
  }
  $target = Join-Path $base $name
  try {
    [System.IO.Directory]::CreateDirectory($target) | Out-Null
    $pathBox.Text = [System.IO.Path]::GetFullPath($target)
  } catch {
    [System.Windows.Forms.MessageBox]::Show("Could not create the folder:`n$($_.Exception.Message)", 'Microphone Utilities Setup') | Out-Null
  }
})

function Clear-PathProblem {
  $pathError.Visible = $false
  $hint.Visible = $true
}

function Show-PathProblem([string]$message) {
  $pathError.Text = $message
  $pathError.Visible = $true
  $hint.Visible = $false
}

function Test-InstallPath([string]$dir) {
  $result = @{ error = ''; full = '' }
  if (-not $dir) {
    $result.error = 'Choose an install folder.'
    return $result
  }
  if (-not [System.IO.Path]::IsPathRooted($dir)) {
    $result.error = 'Enter a full folder path starting with a drive letter, such as C:\Users\You\AppData\Local\Programs\Microphone Utilities.'
    return $result
  }
  try {
    $full = [System.IO.Path]::GetFullPath($dir)
  } catch {
    $result.error = 'Enter a valid folder path.'
    return $result
  }
  if ([System.IO.File]::Exists($full)) {
    $result.error = 'The selected path is a file, not a folder.'
    return $result
  }
  if ([System.IO.Directory]::Exists($full)) {
    $marker = Join-Path $full '.mu-install'
    if ([System.IO.File]::Exists($marker)) {
      $markerText = ''
      try { $markerText = ([System.IO.File]::ReadAllText($marker)).Trim() } catch {}
      if ($markerText -eq 'msi') {
        $result.error = 'This folder contains a Microphone Utilities MSI installation. Uninstall it from Settings > Apps > Installed apps, or choose a different folder.'
        return $result
      }
    } else {
      $entries = @()
      try { $entries = [System.IO.Directory]::GetFileSystemEntries($full) } catch { $entries = @('?') }
      if ($entries.Count -gt 0) {
        $result.error = 'That folder is not empty and is not an existing Microphone Utilities setup installation. Choose an empty folder or the existing setup install folder.'
        return $result
      }
    }
  }
  $result.full = $full
  return $result
}

$pathBox.Add_TextChanged({ Clear-PathProblem })

$installBtn.Add_Click({
  $check = Test-InstallPath $pathBox.Text.Trim().Trim('"')
  if ($check.error) {
    Show-PathProblem $check.error
    return
  }
  Clear-PathProblem
  $full = $check.full
  $startupChoice = 'off'
  if ($startCore.Checked) { $startupChoice = 'core' }
  if ($startTray.Checked) { $startupChoice = 'tray' }
  $script:result = @{
    cancelled = $false
    dir = $full
    startup = $startupChoice
    desktop = $deskBox.Checked
    startmenu = $startBox.Checked
  }
  $form.DialogResult = [System.Windows.Forms.DialogResult]::OK
  $form.Close()
})

$form.Add_Shown({ $form.Activate(); $pathBox.Focus() })
$res = $form.ShowDialog()
if ($res -ne [System.Windows.Forms.DialogResult]::OK -or $null -eq $script:result) {
  $script:result = @{ cancelled = $true }
}
if ($script:result.cancelled) {
  Write-Output 'CANCELLED=1'
} else {
  Write-Output "DIR=$($script:result.dir)"
  Write-Output "STARTUP=$($script:result.startup)"
  Write-Output "DESKTOP=$(if ($script:result.desktop) { '1' } else { '0' })"
  Write-Output "STARTMENU=$(if ($script:result.startmenu) { '1' } else { '0' })"
}
"#;
    let ps_lit = |p: &Path| format!("'{}'", ps_escape(&p.to_string_lossy()));
    let ps_bool = |b: bool| if b { "$true" } else { "$false" };
    let desc = if upgrading {
        "Existing installation found. Files in this folder will be updated in place."
    } else {
        "Choose where the app files go. Browse with Explorer, or create a new folder here."
    };
    script
        .replace("__VERSION__", env!("CARGO_PKG_VERSION"))
        .replace("__DEFAULT_DIR__", &ps_lit(default_dir))
        .replace("__INITIAL_DIR__", &ps_lit(initial_dir))
        .replace("__DESC__", &format!("'{}'", ps_escape(desc)))
        .replace("__START_OFF__", ps_bool(startup == StartupMode::Off))
        .replace("__START_CORE__", ps_bool(startup == StartupMode::Core))
        .replace("__START_TRAY__", ps_bool(startup == StartupMode::Tray))
        .replace("__DESKTOP__", ps_bool(desktop))
        .replace("__STARTMENU__", ps_bool(start_menu))
        .replace("__SETUP_ICON__", &ps_lit(setup_icon_path))
}

fn parse_wizard_output(output: &str) -> Option<WizardResult> {
    let mut cancelled = false;
    let mut dir = None;
    let mut startup = StartupMode::Off;
    let mut desktop = false;
    let mut start_menu = false;
    let mut saw_any = false;
    for raw in output.lines() {
        let line = raw.trim();
        if let Some(v) = line.strip_prefix("CANCELLED=") {
            cancelled = v.trim() == "1";
            saw_any = true;
        } else if let Some(v) = line.strip_prefix("DIR=") {
            let v = v.trim().trim_matches('"');
            if !v.is_empty() {
                dir = Some(PathBuf::from(v));
                saw_any = true;
            }
        } else if let Some(v) = line.strip_prefix("STARTUP=") {
            startup = StartupMode::parse(v).unwrap_or(StartupMode::Off);
        } else if let Some(v) = line.strip_prefix("AUTOSTART=") {
            // Backwards compatibility with older script output.
            startup = if v.trim() == "1" { StartupMode::Core } else { StartupMode::Off };
        } else if let Some(v) = line.strip_prefix("DESKTOP=") {
            desktop = v.trim() == "1";
        } else if let Some(v) = line.strip_prefix("STARTMENU=") {
            start_menu = v.trim() == "1";
        }
    }
    if !saw_any {
        return None;
    }
    Some(WizardResult {
        cancelled,
        dir,
        startup,
        desktop,
        start_menu,
    })
}

#[cfg(windows)]
fn run_wizard_ps(script: &str) -> io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    let temp = std::env::temp_dir();
    let path = temp.join(format!("microphone-utilities-setup-{}.ps1", std::process::id()));
    let mut contents = String::from("\u{feff}");
    contents.push_str(script);
    std::fs::write(&path, contents)?;
    let run_shell = |program: &str| -> io::Result<std::process::Output> {
        let mut cmd = Command::new(program);
        cmd.args([
            "-NoProfile",
            "-STA",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&path);
        cmd.current_dir(&temp);
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.output()
    };
    let output = run_shell("powershell").or_else(|_| run_shell("pwsh"));
    let _ = std::fs::remove_file(&path);
    output
}

#[cfg(windows)]
fn run_setup_wizard(
    default_dir: &Path,
    initial_dir: &Path,
    startup: StartupMode,
    desktop: bool,
    start_menu: bool,
    upgrading: bool,
) -> Result<Option<WizardResult>> {
    let setup_icon = std::env::current_exe().unwrap_or_default();
    let script = wizard_script(
        default_dir,
        initial_dir,
        startup,
        desktop,
        start_menu,
        &setup_icon,
        upgrading,
    );
    match run_wizard_ps(&script) {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(result) = parse_wizard_output(&text) {
                return Ok(Some(result));
            }
            let err = String::from_utf8_lossy(&out.stderr);
            eprintln!(
                "Graphical setup window could not start ({}); using console prompts instead.",
                err.trim()
            );
            Ok(None)
        }
        Err(e) => {
            eprintln!(
                "Graphical setup window is unavailable ({}); using console prompts instead.",
                e
            );
            Ok(None)
        }
    }
}

/// Final "Setup complete" window shown after a wizard install. Returns true
/// when the user leaves "Launch Microphone Utilities now" ticked.
fn finish_script(
    version: &str,
    install_dir: &Path,
    start_menu: bool,
    desktop: bool,
    startup_label: &str,
    setup_icon_path: &Path,
) -> String {
    let ps_lit = |p: &Path| format!("'{}'", ps_escape(&p.to_string_lossy()));
    let yes_no = |b: bool| if b { "yes" } else { "no" };
    let version = ps_escape(version);
    let startup_lit = format!("'{}'", ps_escape(startup_label));
    let script = r#"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
$setupIconPath = __ICON__
$setupIcon = $null
$bodyColor = [System.Drawing.Color]::FromArgb(245, 246, 250)
$cardColor = [System.Drawing.Color]::White
$inkColor = [System.Drawing.Color]::FromArgb(17, 24, 39)
$mutedColor = [System.Drawing.Color]::FromArgb(91, 100, 117)
$accentColor = [System.Drawing.Color]::FromArgb(79, 70, 229)
$borderColor = [System.Drawing.Color]::FromArgb(211, 217, 230)

$form = New-Object System.Windows.Forms.Form
$form.Text = 'Microphone Utilities v__VERSION__ Setup'
try {
  if (Test-Path -LiteralPath $setupIconPath) {
    $setupIcon = [System.Drawing.Icon]::ExtractAssociatedIcon($setupIconPath)
    if ($setupIcon) { $form.Icon = $setupIcon }
  }
} catch {}
$form.StartPosition = 'CenterScreen'
$form.AutoScaleMode = [System.Windows.Forms.AutoScaleMode]::Dpi
$form.AutoScaleDimensions = New-Object System.Drawing.SizeF(96, 96)
$form.ClientSize = New-Object System.Drawing.Size(532, 364)
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.MinimizeBox = $false
$form.BackColor = $bodyColor
$form.Font = New-Object System.Drawing.Font('Segoe UI', 10)

$header = New-Object System.Windows.Forms.Panel
$header.Location = New-Object System.Drawing.Point(0, 0)
$header.Size = New-Object System.Drawing.Size(532, 86)
$header.BackColor = [System.Drawing.Color]::FromArgb(20, 24, 40)
$form.Controls.Add($header)

$logoBox = New-Object System.Windows.Forms.PictureBox
$logoBox.Location = New-Object System.Drawing.Point(24, 22)
$logoBox.Size = New-Object System.Drawing.Size(44, 44)
$logoBox.SizeMode = [System.Windows.Forms.PictureBoxSizeMode]::Zoom
$logoBox.BackColor = [System.Drawing.Color]::Transparent
try {
  if ($setupIcon) { $logoBox.Image = $setupIcon.ToBitmap() }
} catch {}
$header.Controls.Add($logoBox)

$accentBar = New-Object System.Windows.Forms.Panel
$accentBar.Location = New-Object System.Drawing.Point(80, 21)
$accentBar.Size = New-Object System.Drawing.Size(5, 44)
$accentBar.BackColor = [System.Drawing.Color]::FromArgb(129, 140, 248)
$header.Controls.Add($accentBar)

$title = New-Object System.Windows.Forms.Label
$title.Text = 'Setup complete'
$title.Font = New-Object System.Drawing.Font('Segoe UI', 17, [System.Drawing.FontStyle]::Bold)
$title.ForeColor = [System.Drawing.Color]::White
$title.Location = New-Object System.Drawing.Point(94, 16)
$title.AutoSize = $true
$header.Controls.Add($title)

$subtitle = New-Object System.Windows.Forms.Label
$subtitle.Text = 'Microphone Utilities v__VERSION__ is installed.'
$subtitle.Font = New-Object System.Drawing.Font('Segoe UI', 10)
$subtitle.ForeColor = [System.Drawing.Color]::FromArgb(166, 176, 204)
$subtitle.Location = New-Object System.Drawing.Point(96, 48)
$subtitle.AutoSize = $true
$header.Controls.Add($subtitle)

$infoCard = New-Object System.Windows.Forms.Panel
$infoCard.Location = New-Object System.Drawing.Point(24, 104)
$infoCard.Size = New-Object System.Drawing.Size(484, 148)
$infoCard.BackColor = $cardColor
$form.Controls.Add($infoCard)

$pathLabel = New-Object System.Windows.Forms.Label
$pathLabel.Text = 'Installed to'
$pathLabel.Font = New-Object System.Drawing.Font('Segoe UI', 9, [System.Drawing.FontStyle]::Bold)
$pathLabel.ForeColor = $mutedColor
$pathLabel.Location = New-Object System.Drawing.Point(18, 14)
$pathLabel.AutoSize = $true
$infoCard.Controls.Add($pathLabel)

$pathValue = New-Object System.Windows.Forms.Label
$pathValue.Text = __DIR__
$pathValue.ForeColor = $inkColor
$pathValue.Location = New-Object System.Drawing.Point(18, 34)
$pathValue.Size = New-Object System.Drawing.Size(448, 34)
$pathValue.AutoEllipsis = $true
$infoCard.Controls.Add($pathValue)

$tip = New-Object System.Windows.Forms.ToolTip
$tip.SetToolTip($pathValue, __DIR__)

$summary = New-Object System.Windows.Forms.Label
$summary.Text = 'Start Menu shortcut: __STARTMENU__    Desktop shortcut: __DESKTOP__' + [Environment]::NewLine + 'Start with Windows: ' + __STARTUP__
$summary.ForeColor = $mutedColor
$summary.Location = New-Object System.Drawing.Point(18, 76)
$summary.Size = New-Object System.Drawing.Size(448, 54)
$infoCard.Controls.Add($summary)

$launch = New-Object System.Windows.Forms.CheckBox
$launch.Text = 'Launch Microphone Utilities now'
$launch.Location = New-Object System.Drawing.Point(26, 266)
$launch.AutoSize = $true
$launch.FlatStyle = [System.Windows.Forms.FlatStyle]::Flat
$launch.ForeColor = $inkColor
$launch.Checked = $true
$form.Controls.Add($launch)

$note = New-Object System.Windows.Forms.Label
$note.Text = 'Your voice profile and settings are kept separately when you uninstall.'
$note.ForeColor = $mutedColor
$note.Font = New-Object System.Drawing.Font('Segoe UI', 8.75)
$note.Location = New-Object System.Drawing.Point(26, 294)
$note.AutoSize = $true
$form.Controls.Add($note)

$finishBtn = New-Object System.Windows.Forms.Button
$finishBtn.Text = 'Finish'
$finishBtn.Location = New-Object System.Drawing.Point(392, 308)
$finishBtn.Size = New-Object System.Drawing.Size(116, 38)
$finishBtn.BackColor = $accentColor
$finishBtn.ForeColor = [System.Drawing.Color]::White
$finishBtn.FlatStyle = [System.Windows.Forms.FlatStyle]::Flat
$finishBtn.FlatAppearance.BorderSize = 1
$finishBtn.FlatAppearance.BorderColor = $accentColor
$finishBtn.FlatAppearance.MouseOverBackColor = [System.Drawing.Color]::FromArgb(67, 56, 202)
$finishBtn.FlatAppearance.MouseDownBackColor = [System.Drawing.Color]::FromArgb(55, 48, 163)
$finishBtn.Font = New-Object System.Drawing.Font('Segoe UI', 10, [System.Drawing.FontStyle]::Bold)
$finishBtn.Cursor = [System.Windows.Forms.Cursors]::Hand
$finishBtn.DialogResult = [System.Windows.Forms.DialogResult]::OK
$form.Controls.Add($finishBtn)
$form.AcceptButton = $finishBtn

$form.Add_Shown({ $form.Activate(); $finishBtn.Focus() })
$res = $form.ShowDialog()
if ($res -eq [System.Windows.Forms.DialogResult]::OK -and $launch.Checked) {
  Write-Output 'LAUNCH=1'
} else {
  Write-Output 'LAUNCH=0'
}
"#;
    script
        .replace("__VERSION__", &version)
        .replace("__DIR__", &ps_lit(install_dir))
        .replace("__STARTMENU__", yes_no(start_menu))
        .replace("__DESKTOP__", yes_no(desktop))
        .replace("__STARTUP__", &startup_lit)
        .replace("__ICON__", &ps_lit(setup_icon_path))
}

fn parse_finish_launch(output: &str) -> Option<bool> {
    for line in output.lines() {
        if let Some(value) = line.trim().strip_prefix("LAUNCH=") {
            return Some(value.trim() == "1");
        }
    }
    None
}

#[cfg(windows)]
fn run_finish_dialog(
    version: &str,
    install_dir: &Path,
    start_menu: bool,
    desktop: bool,
    startup_label: &str,
) -> Option<bool> {
    let setup_icon = std::env::current_exe().unwrap_or_default();
    let script = finish_script(
        version,
        install_dir,
        start_menu,
        desktop,
        startup_label,
        &setup_icon,
    );
    let out = run_wizard_ps(&script).ok()?;
    parse_finish_launch(&String::from_utf8_lossy(&out.stdout))
}

/// Batch launcher for uninstall. It deliberately does not expand command-line
/// arguments: `%~1` parsing in a .cmd file can be broken out of with quotes and
/// command separators. The companion PowerShell script reads the original
/// launcher command line safely instead.
fn uninstall_cmd_script() -> String {
    // Keep the Powershell call and the exit on one compound line. The
    // uninstaller may delete this .cmd file before cmd.exe returns, so cmd must
    // not read another line from disk after Powershell exits (that prints
    // "The system cannot find the path specified" and returns exit code 1).
    // No delayed expansion: it would corrupt an install path containing `!`.
    "@echo off\r\n\
     powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"%~dp0uninstall.ps1\" & if errorlevel 1 (exit /b 1) else (exit /b 0)\r\n"
        .to_string()
}

/// PowerShell uninstall helper written beside `uninstall.cmd`. Switches are
/// classified from the parent cmd.exe command line with regex matching only.
/// In ask mode the fallback shows a native Yes/No prompt and never deletes
/// files without consent.
fn uninstall_ps1_script(install_dir: &Path, marker_text: &str) -> String {
    let dir = ps_escape(&install_dir.to_string_lossy());
    let marker = ps_escape(marker_text.trim());
    let cleanup = format!(
        "Start-Sleep -Milliseconds 2500; $d = '{dir}'; Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object {{ $_.ExecutablePath -and $_.ExecutablePath.StartsWith($d + '\\', [System.StringComparison]::OrdinalIgnoreCase) }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}; Start-Sleep -Milliseconds 400; for ($i = 0; $i -lt 60; $i++) {{ if (-not (Test-Path -LiteralPath $d)) {{ break }}; $m = Get-Content -LiteralPath (Join-Path $d '.mu-install') -Raw -ErrorAction SilentlyContinue; if ($null -eq $m -or $m.Trim() -ne '{marker}') {{ break }}; Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 500 }}"
    );
    format!(
        "$ErrorActionPreference = 'SilentlyContinue'\r\n\
         $dir = '{dir}'\r\n\
         $exe = Join-Path $dir 'microphone-utilities.exe'\r\n\
         $mode = 'ask'\r\n\
         try {{\r\n\
           $me = Get-CimInstance Win32_Process -Filter \"ProcessId=$PID\" -ErrorAction Stop\r\n\
           $parent = Get-CimInstance Win32_Process -Filter \"ProcessId=$($me.ParentProcessId)\" -ErrorAction Stop\r\n\
           $line = [string]$parent.CommandLine\r\n\
           if ($line -match '(?i)(?:^|\\s)\"?((/S)|(/SILENT)|(--silent)|(/REMOVE)|(--remove-files))\"?(?:\\s|$)') {{ $mode = 'remove' }}\r\n\
           elseif ($line -match '(?i)(?:^|\\s)\"?((/KEEP)|(--keep-files))\"?(?:\\s|$)') {{ $mode = 'keep' }}\r\n\
         }} catch {{ }}\r\n\
         if (Test-Path -LiteralPath $exe) {{\r\n\
           $exeArgs = @('--uninstall')\r\n\
           if ($mode -eq 'remove') {{ $exeArgs = @('--uninstall', '--remove-files') }}\r\n\
           elseif ($mode -eq 'keep') {{ $exeArgs = @('--uninstall', '--keep-files') }}\r\n\
           $p = Start-Process -FilePath $exe -ArgumentList $exeArgs -PassThru; if ($p) {{ $p.WaitForExit() }}\r\n\
           if ($p -and $p.ExitCode -eq 0) {{ exit 0 }}\r\n\
         }}\r\n\
         Write-Host 'The app executable could not run uninstall; removing startup, registration, and shortcuts directly.'\r\n\
         Remove-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name '{RUN_VALUE}' -ErrorAction SilentlyContinue\r\n\
         Remove-Item -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Microphone Utilities' -Recurse -Force -ErrorAction SilentlyContinue\r\n\
         foreach ($folder in @('Programs', 'Desktop')) {{\r\n\
           $lnk = Join-Path ([Environment]::GetFolderPath($folder)) 'Microphone Utilities.lnk'\r\n\
           if (Test-Path -LiteralPath $lnk) {{\r\n\
             $owned = $false\r\n\
             try {{\r\n\
               $s = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)\r\n\
               $target = [string]$s.TargetPath\r\n\
               $owned = $target -and $target.StartsWith($dir + '\\', [System.StringComparison]::OrdinalIgnoreCase)\r\n\
             }} catch {{ }}\r\n\
             if ($owned) {{ Remove-Item -LiteralPath $lnk -Force -ErrorAction SilentlyContinue }}\r\n\
           }}\r\n\
         }}\r\n\
         Remove-Item -LiteralPath (Join-Path $env:APPDATA 'Microphone Utilities\\Microphone Utilities\\config\\autostart-hidden.vbs') -Force -ErrorAction SilentlyContinue\r\n\
         if ($mode -eq 'ask') {{\r\n\
           Add-Type -AssemblyName System.Windows.Forms\r\n\
           $answer = [System.Windows.Forms.MessageBox]::Show(\"Microphone Utilities could not run its own uninstaller. Remove the program folder?`n`n$dir\", 'Uninstall Microphone Utilities', [System.Windows.Forms.MessageBoxButtons]::YesNo, [System.Windows.Forms.MessageBoxIcon]::Question, [System.Windows.Forms.MessageBoxDefaultButton]::Button2)\r\n\
           if ($answer -eq [System.Windows.Forms.DialogResult]::Yes) {{ $mode = 'remove' }} else {{ $mode = 'keep' }}\r\n\
         }}\r\n\
         if ($mode -eq 'keep') {{\r\n\
           Write-Host 'Removed Microphone Utilities shortcuts, startup entry, and registration. Program files were kept in the install folder.'\r\n\
           exit 0\r\n\
         }}\r\n\
         Write-Host 'Removed Microphone Utilities. Your voice profile and settings were kept.'\r\n\
         Start-Process -FilePath 'powershell' -WindowStyle Hidden -ArgumentList @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-Command', '{cleanup}') | Out-Null\r\n\
         exit 0\r\n",
        cleanup = ps_escape(&cleanup)
    )
}

#[cfg(test)]
fn uninstall_script(install_dir: &Path) -> String {
    format!(
        "{}\n{}",
        uninstall_cmd_script(),
        uninstall_ps1_script(install_dir, &format!("{}#test", env!("CARGO_PKG_VERSION")))
    )
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m, d)
}

fn install_date_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    format!("{:04}{:02}{:02}", y, m, d)
}

fn enable_autostart(exe: &Path, mode: StartupMode) -> Result<()> {
    if mode == StartupMode::Off {
        return Ok(());
    }
    // Ensure the feature segments are installed, then create the hidden VBS/Run entry.
    // Tray startup also needs tray-ui, otherwise the helper exits without a tray icon.
    let feature_list = if mode == StartupMode::Tray {
        "autostart,tray-ui"
    } else {
        "autostart"
    };
    let features = vec!["features".to_string(), "install".to_string(), feature_list.to_string()];
    let (ok, out, err) = run_hidden(&exe.to_string_lossy(), &features)
        .with_context(|| format!("failed to run {}", exe.display()))?;
    if !ok {
        bail!(
            "could not enable the required features: {} {}",
            out.trim(),
            err.trim()
        );
    }
    let mut cmd = hidden_command(&exe.to_string_lossy());
    cmd.arg("--install-autostart");
    if mode == StartupMode::Tray {
        cmd.arg("--autostart-tray");
    }
    let out = cmd
        .output()
        .with_context(|| format!("failed to run {}", exe.display()))?;
    if !out.status.success() {
        bail!(
            "{} {}",
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

fn install(opts: &Options, entries: Vec<PayloadEntry>) -> Result<()> {
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    for e in entries {
        files.insert(e.name, e.data);
    }
    let exe_bytes = files
        .remove("microphone-utilities.exe")
        .ok_or_else(|| anyhow!("setup payload is missing microphone-utilities.exe"))?;
    let version = env!("CARGO_PKG_VERSION");
    let previous_dir = existing_setup_install_dir();
    #[allow(unused_mut)]
    let mut wizard: Option<WizardResult> = None;
    #[cfg(windows)]
    if !opts.silent && !opts.no_ui {
        let default_dir = default_install_dir()?;
        let initial_dir = opts
            .dir
            .clone()
            .or_else(|| previous_dir.clone())
            .unwrap_or_else(|| default_dir.clone());
        let upgrading = initial_dir.join(INSTALL_MARKER).is_file();
        wizard = run_setup_wizard(
            &default_dir,
            &initial_dir,
            opts.startup.unwrap_or(StartupMode::Off),
            opts.desktop.unwrap_or(false),
            opts.start_menu.unwrap_or(true),
            upgrading,
        )?;
        if wizard.as_ref().map(|w| w.cancelled).unwrap_or(false) {
            println!("Installation cancelled.");
            return Ok(());
        }
    }
    let console_interactive = !opts.silent && (opts.no_ui || wizard.is_none());
    // A double-clicked GUI launch with no console must not silently fall back
    // to console prompts (which would treat EOF as "Yes"). Fail with a clear
    // message when the wizard failed and stdin is not a terminal.
    if !opts.silent && !opts.no_ui && wizard.is_none() && !{
        use std::io::IsTerminal;
        std::io::stdin().is_terminal()
    } {
        let msg = "The graphical setup window could not start. Run setup from a terminal, or use /NOUI or /S for scripted installs.";
        #[cfg(windows)]
        show_message("Microphone Utilities Setup", msg, true);
        bail!("{}", msg);
    }
    let install_dir = if let Some(w) = &wizard {
        w.dir
            .clone()
            .ok_or_else(|| anyhow!("setup wizard did not return an install directory"))?
    } else if let Some(d) = &opts.dir {
        d.clone()
    } else if let Some(d) = previous_dir {
        d
    } else {
        default_install_dir()?
    };
    if install_dir.exists() && !install_dir.is_dir() {
        bail!(
            "install path exists and is not a directory: {}",
            install_dir.display()
        );
    }
    let existing_marker = read_install_marker(&install_dir);
    let existing_install = existing_marker.is_some();
    if existing_marker.as_deref() == Some("msi") {
        bail!(
            "Microphone Utilities is installed in this folder by the MSI installer. Uninstall it from Settings > Apps > Installed apps, or choose a different folder."
        );
    }
    if install_dir.is_dir() {
        let non_empty = std::fs::read_dir(&install_dir)
            .map(|mut it| it.next().is_some())
            .unwrap_or(false);
        if non_empty && !existing_install {
            bail!(
                "install folder is not empty and is not an existing Microphone Utilities installation: {}. Choose an empty folder or an existing installation folder.",
                install_dir.display()
            );
        }
    }

    if console_interactive {
        println!("Microphone Utilities v{} Setup", version);
        println!("Installs for the current user (no administrator rights needed).");
        println!("Install location: {}", install_dir.display());
        println!();
        if !prompt_yes_no("Proceed with installation?", true) {
            println!("Installation cancelled.");
            return Ok(());
        }
    }

    let startup = opts
        .startup
        .or_else(|| wizard.as_ref().map(|w| w.startup))
        .unwrap_or_else(|| {
            if console_interactive && prompt_yes_no("Start automatically at Windows logon?", false) {
                if prompt_yes_no("Show a tray icon at logon (instead of core only)?", false) {
                    StartupMode::Tray
                } else {
                    StartupMode::Core
                }
            } else {
                StartupMode::Off
            }
        });
    let autostart = startup != StartupMode::Off;
    let desktop = opts
        .desktop
        .or_else(|| wizard.as_ref().map(|w| w.desktop))
        .unwrap_or_else(|| console_interactive && prompt_yes_no("Create a Desktop shortcut?", false));
    let start_menu = opts
        .start_menu
        .or_else(|| wizard.as_ref().map(|w| w.start_menu))
        .unwrap_or_else(|| !console_interactive || prompt_yes_no("Create a Start Menu shortcut?", true));

    std::fs::create_dir_all(&install_dir)
        .with_context(|| format!("failed to create install directory {}", install_dir.display()))?;
    // Write the unique marker first. An uninstall cleanup helper from an older
    // install compares this value and stops when it changes, so it cannot
    // delete files while a reinstall is in progress.
    let marker_path = install_dir.join(INSTALL_MARKER);
    let marker_value = install_marker_value(version);
    std::fs::write(&marker_path, format!("{marker_value}\n"))
        .with_context(|| format!("failed to write {}", marker_path.display()))?;

    let exe_path = install_dir.join("microphone-utilities.exe");
    write_install_file(&exe_path, &exe_bytes)?;
    let mut installed_docs = Vec::new();
    for doc in ["README.md", "LICENSE", "THIRD_PARTY.md"] {
        if let Some(data) = files.remove(doc) {
            write_install_file(&install_dir.join(doc), &data)?;
            installed_docs.push(doc);
        }
    }
    let uninstall_path = install_dir.join("uninstall.cmd");
    std::fs::write(&uninstall_path, uninstall_cmd_script())
        .with_context(|| format!("failed to write {}", uninstall_path.display()))?;
    let uninstall_ps1_path = install_dir.join("uninstall.ps1");
    std::fs::write(&uninstall_ps1_path, uninstall_ps1_script(&install_dir, &marker_value))
        .with_context(|| format!("failed to write {}", uninstall_ps1_path.display()))?;

    if start_menu {
        create_shortcut("Programs", &exe_path, "", &install_dir)
            .context("failed to create Start Menu shortcut")?;
    } else if existing_install {
        if let Err(e) = remove_shortcut_if_owned("Programs", &exe_path) {
            eprintln!("Warning: could not remove the previous Start Menu shortcut: {e:#}");
        }
    }
    if desktop {
        create_shortcut("Desktop", &exe_path, "", &install_dir)
            .context("failed to create Desktop shortcut")?;
    } else if existing_install {
        if let Err(e) = remove_shortcut_if_owned("Desktop", &exe_path) {
            eprintln!("Warning: could not remove the previous Desktop shortcut: {e:#}");
        }
    }

    if !opts.no_add_remove {
        let dir_s = install_dir.to_string_lossy();
        let exe_s = exe_path.to_string_lossy();
        // Windows-native entries: Apps & Features runs the app directly. The
        // normal entry asks whether to remove the program folder; the quiet
        // entry removes it without prompting (used by silent/managed uninstall).
        let uninstall_string = format!("\"{}\" --uninstall", exe_s);
        let quiet_uninstall_string = format!("\"{}\" --uninstall --remove-files", exe_s);
        let size_bytes = std::fs::metadata(&exe_path).map(|m| m.len()).unwrap_or(0)
            + std::fs::metadata(install_dir.join("README.md"))
                .map(|m| m.len())
                .unwrap_or(0)
            + std::fs::metadata(install_dir.join("LICENSE"))
                .map(|m| m.len())
                .unwrap_or(0)
            + std::fs::metadata(install_dir.join("THIRD_PARTY.md"))
                .map(|m| m.len())
                .unwrap_or(0)
            + std::fs::metadata(&uninstall_path).map(|m| m.len()).unwrap_or(0)
            + std::fs::metadata(&marker_path).map(|m| m.len()).unwrap_or(0);
        let estimated_kb = (size_bytes / 1024).max(1);
        reg_add(UNINSTALL_KEY, "DisplayName", "REG_SZ", "Microphone Utilities")?;
        reg_add(UNINSTALL_KEY, "DisplayVersion", "REG_SZ", version)?;
        reg_add(UNINSTALL_KEY, "Publisher", "REG_SZ", "VarishVJ")?;
        reg_add(UNINSTALL_KEY, "URLInfoAbout", "REG_SZ", "https://github.com/VarishVJ/Microphone-Utilities")?;
        reg_add(UNINSTALL_KEY, "InstallLocation", "REG_SZ", &dir_s)?;
        reg_add(UNINSTALL_KEY, "InstallDate", "REG_SZ", &install_date_string())?;
        reg_add(
            UNINSTALL_KEY,
            "EstimatedSize",
            "REG_DWORD",
            &estimated_kb.to_string(),
        )?;
        reg_add(UNINSTALL_KEY, "DisplayIcon", "REG_SZ", &exe_s)?;
        reg_add(UNINSTALL_KEY, "UninstallString", "REG_SZ", &uninstall_string)?;
        reg_add(
            UNINSTALL_KEY,
            "QuietUninstallString",
            "REG_SZ",
            &quiet_uninstall_string,
        )?;
        reg_add(UNINSTALL_KEY, "NoModify", "REG_DWORD", "1")?;
        reg_add(UNINSTALL_KEY, "NoRepair", "REG_DWORD", "1")?;
    } else if existing_install {
        // A reinstall with /NOADDREMOVE must not leave the old Apps & Features entry.
        reg_delete_key(UNINSTALL_KEY);
    }

    let mut autostart_error: Option<String> = None;
    if autostart {
        if let Err(e) = enable_autostart(&exe_path, startup) {
            eprintln!(
                "Warning: Microphone Utilities was installed at {}, but enabling logon auto-start failed: {:#}",
                install_dir.display(),
                e
            );
            eprintln!(
                "You can enable Start with Windows later in Settings > Start with Windows, or with `\"{}\" --install-autostart`.",
                exe_path.display()
            );
            autostart_error = Some(format!("{e:#}"));
        }
    } else if existing_install {
        // A reinstall that turns startup Off must clear the old Run entry/VBS.
        if let Err(e) = remove_autostart(&exe_path) {
            eprintln!("Warning: could not remove the previous logon auto-start entry: {e:#}");
        }
    }

    let launch_hint = match (start_menu, desktop) {
        (true, true) => "Launch Microphone Utilities from the Start Menu or Desktop shortcut to open the app window, or run `microphone-utilities enroll` to train your voice profile.".to_string(),
        (true, false) => "Launch Microphone Utilities from the Start Menu shortcut to open the app window, or run `microphone-utilities enroll` to train your voice profile.".to_string(),
        (false, true) => "Launch Microphone Utilities from the Desktop shortcut to open the app window, or run `microphone-utilities enroll` to train your voice profile.".to_string(),
        (false, false) => format!(
            "Launch Microphone Utilities by running \"{}\" (or `\"{}\" ui`) to open the app window, or run `microphone-utilities enroll` to train your voice profile.",
            exe_path.display(),
            exe_path.display()
        ),
    };
    let startup_summary = if autostart {
        match &autostart_error {
            Some(err) => format!("not enabled (failed: {err})"),
            None => format!("enabled ({})", startup.label()),
        }
    } else {
        "not enabled".to_string()
    };

    println!("Installed Microphone Utilities v{} to {}", version, install_dir.display());
    println!("  executable: {}", exe_path.display());
    if !installed_docs.is_empty() {
        println!("  docs: {}", installed_docs.join(", "));
    }
    println!(
        "  Start Menu shortcut: {}",
        if start_menu { "created (opens the app window)" } else { "skipped" }
    );
    println!(
        "  Desktop shortcut: {}",
        if desktop { "created" } else { "skipped" }
    );
    println!("  logon auto-start: {}", startup_summary);
    if !opts.no_add_remove {
        println!("  Uninstall: Windows Settings > Apps > Installed apps, or run {}", uninstall_path.display());
    }
    println!("{}", launch_hint);

    #[cfg(windows)]
    if wizard.is_some() && !opts.silent {
        let launch = run_finish_dialog(
            version,
            &install_dir,
            start_menu,
            desktop,
            &startup_summary,
        );
        match launch {
            Some(true) => {
                let _ = Command::new(&exe_path)
                    .current_dir(&install_dir)
                    .spawn();
            }
            Some(false) => {}
            None => {
                let launch_line = match (start_menu, desktop) {
                    (true, true) => "Launch it from the Start Menu or Desktop shortcut to open the app window.".to_string(),
                    (true, false) => "Launch it from the Start Menu shortcut to open the app window.".to_string(),
                    (false, true) => "Launch it from the Desktop shortcut to open the app window.".to_string(),
                    (false, false) => format!("Launch it by running:\n{}", exe_path.display()),
                };
                show_message(
                    "Microphone Utilities Setup",
                    &format!(
                        "Microphone Utilities v{} was installed to:\n{}\n\n{}\n\nStart Menu shortcut: {}\nDesktop shortcut: {}\nStart with Windows: {}",
                        version,
                        install_dir.display(),
                        launch_line,
                        if start_menu { "yes" } else { "no" },
                        if desktop { "yes" } else { "no" },
                        startup_summary
                    ),
                    false,
                );
            }
        }
    }
    Ok(())
}

/// The setup EXE is a Windows GUI program so double-clicking it never opens a
/// console window. When it is started with arguments from a terminal (or with
/// redirected output), attach to the parent console / keep inherited handles
/// so `--help`, `/NOUI`, and silent install logs still work.
#[cfg(windows)]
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    setup_windows_stdio(!args.is_empty());
    #[cfg_attr(not(windows), allow(unused_variables))]
    let silent_or_console = args.iter().any(|arg| {
        matches!(
            arg.to_lowercase().as_str(),
            "/s" | "-s" | "--silent" | "/noui" | "--no-ui"
        )
    });
    if let Err(e) = run() {
        eprintln!("Setup error: {:#}", e);
        #[cfg(windows)]
        if !silent_or_console {
            show_message(
                "Microphone Utilities Setup",
                &format!("Setup could not finish:\n{:#}", e),
                true,
            );
        }
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = parse_args(&args)?;
    if opts.help {
        println!("{}", usage());
        return Ok(());
    }
    let entries = read_embedded_payload()?;
    install(&opts, entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_bundle(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(BUNDLE_MAGIC);
        b.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (name, data) in entries {
            b.extend_from_slice(&(name.len() as u32).to_le_bytes());
            b.extend_from_slice(name.as_bytes());
            b.extend_from_slice(&(data.len() as u64).to_le_bytes());
            b.extend_from_slice(data);
        }
        b
    }

    fn append_payload(mut stub: Vec<u8>, bundle: &[u8]) -> Vec<u8> {
        stub.extend_from_slice(bundle);
        stub.extend_from_slice(&(bundle.len() as u64).to_le_bytes());
        stub.extend_from_slice(&crc32fast::hash(bundle).to_le_bytes());
        stub.extend_from_slice(&0u32.to_le_bytes());
        stub.extend_from_slice(FOOTER_MAGIC);
        stub
    }

    #[test]
    fn payload_bundle_extracts_and_verifies_crc() {
        let bundle = make_bundle(&[("microphone-utilities.exe", b"MZ-fake"), ("README.md", b"hello")]);
        let stub = append_payload(b"MZ-stub".to_vec(), &bundle);
        let entries = extract_payload_from_bytes(&stub).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "microphone-utilities.exe");
        assert_eq!(entries[0].data, b"MZ-fake");
        assert_eq!(entries[1].name, "README.md");

        let mut corrupt = stub.clone();
        let idx = corrupt.len() - FOOTER_LEN - 1;
        corrupt[idx] ^= 0xff;
        let err = extract_payload_from_bytes(&corrupt).unwrap_err().to_string();
        assert!(err.contains("checksum mismatch"), "unexpected error: {err}");

        let err = extract_payload_from_bytes(b"MZ-only-stub").unwrap_err().to_string();
        assert!(err.contains("no embedded setup payload"), "unexpected error: {err}");
    }

    #[test]
    fn usage_keeps_indented_option_lines() {
        let help = usage();
        assert!(help.starts_with("Microphone Utilities Setup\n\nUsage: microphone-utilities-setup.exe [options]\n\nOptions:\n"));
        assert!(help.contains("\n  /S, --silent"));
        assert!(help.contains("\n  /DIR=<path>, /D=<path>, --dir <path>"));
        assert!(help.contains("\n  /NOADDREMOVE"));
        assert!(help.contains("\n  /?, --help, -h"));
        assert!(!help.contains("\n/S, --silent"));
    }

    #[test]
    fn parses_setup_flags() {
        let opts = parse_args(&[
            "/S".into(),
            "--dir".into(),
            r"C:\Temp\MU Test".into(),
            "/AUTOSTART".into(),
            "--no-start-menu".into(),
        ])
        .unwrap();
        assert!(opts.silent);
        assert_eq!(opts.dir, Some(PathBuf::from(r"C:\Temp\MU Test")));
        assert_eq!(opts.startup, Some(StartupMode::Core));
        assert_eq!(opts.start_menu, Some(false));
        assert_eq!(opts.desktop, None);
        assert!(!opts.no_ui);

        let opts = parse_args(&["/DIR=C:\\MU".into(), "/NODESKTOP".into(), "/NOUI".into()]).unwrap();
        assert_eq!(opts.dir, Some(PathBuf::from(r"C:\MU")));
        assert_eq!(opts.desktop, Some(false));
        assert!(opts.no_ui);
        let opts = parse_args(&["/STARTUP=tray".into()]).unwrap();
        assert_eq!(opts.startup, Some(StartupMode::Tray));
        let opts = parse_args(&["/DIR=\"C:\\Temp\\A B\"".into()]).unwrap();
        assert_eq!(opts.dir, Some(PathBuf::from(r"C:\Temp\A B")));
        let opts = parse_args(&["/D".into(), "\"C:\\Temp\\Quoted\"".into()]).unwrap();
        assert_eq!(opts.dir, Some(PathBuf::from(r"C:\Temp\Quoted")));
        let opts = parse_args(&["--startup".into(), "core".into()]).unwrap();
        assert_eq!(opts.startup, Some(StartupMode::Core));
        let opts = parse_args(&["/AUTOSTART_TRAY".into()]).unwrap();
        assert_eq!(opts.startup, Some(StartupMode::Tray));
        let opts = parse_args(&["/NOAUTOSTART".into()]).unwrap();
        assert_eq!(opts.startup, Some(StartupMode::Off));
        assert!(parse_args(&["/STARTUP=bogus".into()]).is_err());
        assert!(parse_args(&["/bogus".into()]).is_err());
    }

    #[test]
    fn wizard_script_has_polished_layout_and_startup_modes() {
        let script = wizard_script(
            Path::new(r"C:\Users\Test User\AppData\Local\Programs\Microphone Utilities"),
            Path::new(r"C:\Custom O'Brien"),
            StartupMode::Tray,
            false,
            true,
            Path::new(r"C:\Program Files\Microphone Utilities\mu-setup.exe"),
            false,
        );
        assert!(script.contains("FolderBrowserDialog"));
        assert!(script.contains("ShowNewFolderButton = $true"));
        assert!(script.contains("New folder..."));
        assert!(script.contains("CreateDirectory($target)"));
        assert!(script.contains(r"C:\Custom O''Brien"));
        assert!(script.contains("$startOff.Checked = $false"));
        assert!(script.contains("$startCore.Checked = $false"));
        assert!(script.contains("$startTray.Checked = $true"));
        assert!(script.contains("$deskBox.Checked = $false"));
        assert!(script.contains("$startBox.Checked = $true"));
        assert!(script.contains("Initialize-FlatButton"));
        assert!(script.contains("Microphone Utilities"));
        assert!(script.contains("Start with Windows"));
        assert!(script.contains("STARTUP="));
        assert!(script.contains("AutoScaleMode"));
        assert!(script.contains("IsPathRooted"));
        assert!(script.contains("markerText -eq 'msi'"));
        assert!(script.contains("$dlg.ShowDialog($form)"));
        assert!(script.contains("FlatAppearance.MouseOverBackColor"));
        assert!(script.contains("FlatAppearance.MouseDownBackColor"));
        assert!(script.contains("$logoBox.Image = $setupIcon.ToBitmap()"));
        assert!(script.contains("Test-InstallPath"));
        assert!(script.contains("$pathBox.Add_TextChanged({ Clear-PathProblem })"));
        assert!(script.contains("Show-PathProblem"));
        assert!(script.contains("Choose where the app files go."));
        assert!(script.contains(&format!("Version {}", env!("CARGO_PKG_VERSION"))));
        assert!(!script.contains("__VERSION__"));
        assert!(!script.contains("__DEFAULT_DIR__"));
        assert!(!script.contains("__INITIAL_DIR__"));
        assert!(script.contains("ExtractAssociatedIcon"));
        assert!(script.contains(r"C:\Program Files\Microphone Utilities\mu-setup.exe"));
        assert!(!script.contains("__START_TRAY__"));
        assert!(!script.contains("__START_CORE__"));
        assert!(!script.contains("__START_OFF__"));
        assert!(!script.contains("__SETUP_ICON__"));
    }

    #[test]
    fn parses_wizard_output() {
        let out = "noise\r\nDIR=C:\\Users\\Test User\\New App\r\nSTARTUP=tray\r\nDESKTOP=0\r\nSTARTMENU=1\r\n";
        let r = parse_wizard_output(out).unwrap();
        assert!(!r.cancelled);
        assert_eq!(r.dir, Some(PathBuf::from(r"C:\Users\Test User\New App")));
        assert_eq!(r.startup, StartupMode::Tray);
        assert!(!r.desktop);
        assert!(r.start_menu);
        let legacy = parse_wizard_output("DIR=C:\\Legacy\r\nAUTOSTART=1\r\n").unwrap();
        assert_eq!(legacy.startup, StartupMode::Core);
        let c = parse_wizard_output("CANCELLED=1\r\n").unwrap();
        assert!(c.cancelled);
        assert!(parse_wizard_output("").is_none());
    }

    #[test]
    fn uninstall_script_removes_metadata_and_schedules_cleanup() {
        let dir = Path::new(r"C:\Users\Test User\AppData\Local\Programs\Microphone Utilities");
        let cmd = uninstall_cmd_script();
        let script = uninstall_script(dir);
        assert!(cmd.contains("uninstall.ps1"));
        // Exit on the same compound line so deleting uninstall.cmd cannot break cmd.exe.
        assert!(cmd.contains("if errorlevel 1 (exit /b 1) else (exit /b 0)"));
        assert!(!cmd.contains("EnableDelayedExpansion"));
        // The batch file never expands user arguments into its command line.
        assert!(!cmd.contains("%~1"));
        assert!(!cmd.contains("%*"));
        assert!(script.contains("$dir = 'C:\\Users\\Test User\\AppData\\Local\\Programs\\Microphone Utilities'"));
        assert!(script.contains("Join-Path $dir 'microphone-utilities.exe'"));
        assert!(script.contains("@('--uninstall', '--remove-files')"));
        assert!(script.contains("@('--uninstall', '--keep-files')"));
        assert!(script.contains("ParentProcessId"));
        // Wait only for the uninstaller, not its detached cleanup helper.
        assert!(script.contains("$p.WaitForExit()"));
        assert!(!script.contains("-Wait -PassThru"));
        assert!(script.contains("MessageBox"));
        // Fallback shortcut cleanup only removes shortcuts owned by this install folder.
        assert!(script.contains("$target.StartsWith($dir + '\\', [System.StringComparison]::OrdinalIgnoreCase)"));
        assert!(!script.contains("Join-Path ([Environment]::GetFolderPath('Programs')) 'Microphone Utilities.lnk') -Force"));
        assert!(script.contains("Remove-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run'"));
        assert!(script.contains("autostart-hidden.vbs"));
        assert!(script.contains(".mu-install"));
        assert!(!script.contains("%~1"));
        // Single quotes in paths are doubled for PowerShell.
        let quoted = uninstall_ps1_script(
            Path::new(r"C:\Users\O'Brien\AppData\Local\Programs\Microphone Utilities"),
            "1.2.3#42-100",
        );
        assert!(quoted.contains("O''Brien"));
        assert!(script.contains("#test"));
    }

    #[test]
    fn parses_install_location_from_reg_query() {
        let output = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Microphone Utilities\r\n    InstallLocation    REG_SZ    C:\\Users\\Test User\\Apps\\Microphone Utilities\r\n";
        assert_eq!(
            parse_reg_install_location(output),
            Some(PathBuf::from(r"C:\Users\Test User\Apps\Microphone Utilities"))
        );
        assert_eq!(
            parse_reg_install_location("    InstallLocation    REG_SZ    \"C:\\Quoted Path\\MU\"\r\n"),
            Some(PathBuf::from(r"C:\Quoted Path\MU"))
        );
        assert_eq!(parse_reg_install_location("    InstallLocation    REG_SZ    \r\n"), None);
        assert_eq!(parse_reg_install_location("    Other    REG_SZ    C:\\MU\r\n"), None);
        assert_eq!(parse_reg_install_location(""), None);
    }

    #[test]
    fn install_marker_is_versioned_and_unique() {
        let marker = install_marker_value("9.8.7");
        assert!(marker.starts_with("9.8.7#"));
        assert!(marker.contains('-'));
        let dir = std::env::temp_dir().join(format!("mu_setup_marker_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_install_marker(&dir), None);
        std::fs::write(dir.join(INSTALL_MARKER), format!("{marker}\n")).unwrap();
        assert_eq!(read_install_marker(&dir), Some(marker));
        std::fs::write(dir.join(INSTALL_MARKER), "msi\n").unwrap();
        assert_eq!(read_install_marker(&dir).as_deref(), Some("msi"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_date_formatting_is_valid() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_000), (2024, 10, 4));
        let date = install_date_string();
        assert_eq!(date.len(), 8);
        assert!(date.chars().all(|c| c.is_ascii_digit()));
        assert!(date.starts_with("20"));
    }

    #[test]
    fn wizard_upgrade_mode_changes_description() {
        let script = wizard_script(
            Path::new(r"C:\Default"),
            Path::new(r"C:\Existing"),
            StartupMode::Off,
            false,
            true,
            Path::new(r"C:\Setup.exe"),
            true,
        );
        assert!(script.contains("Existing installation found. Files in this folder will be updated in place."));
        assert!(!script.contains("Choose where the app files go."));
        assert!(script.contains("$startOff.Checked = $true"));
    }

    #[test]
    fn finish_dialog_shows_summary_and_launch_option() {
        let script = finish_script(
            "1.2.3",
            Path::new(r"C:\Users\O'Brien\Microphone Utilities"),
            true,
            false,
            "enabled (core only (no tray icon))",
            Path::new(r"C:\Setup.exe"),
        );
        assert!(script.contains("Setup complete"));
        assert!(script.contains("Microphone Utilities v1.2.3 is installed."));
        assert!(script.contains(r"C:\Users\O''Brien\Microphone Utilities"));
        assert!(script.contains("Start Menu shortcut: yes"));
        assert!(script.contains("Desktop shortcut: no"));
        assert!(script.contains("Launch Microphone Utilities now"));
        assert!(script.contains("$launch.Checked = $true"));
        assert!(script.contains("LAUNCH=1"));
        assert!(script.contains("LAUNCH=0"));
        assert!(!script.contains("__VERSION__"));
        assert!(!script.contains("__DIR__"));
        assert!(!script.contains("__ICON__"));
        assert!(!script.contains("__STARTUP__"));
        assert!(!script.contains("__DESKTOP__"));
        assert!(!script.contains("__STARTMENU__"));

        assert_eq!(parse_finish_launch("noise\r\nLAUNCH=1\r\n"), Some(true));
        assert_eq!(parse_finish_launch("LAUNCH=0\r\n"), Some(false));
        assert_eq!(parse_finish_launch("nothing"), None);
    }
}
