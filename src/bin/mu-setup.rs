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
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Microphone Utilities";
const INSTALL_MARKER: &str = ".mu-install";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
struct PayloadEntry {
    name: String,
    data: Vec<u8>,
}

#[derive(Debug, Default, PartialEq)]
struct Options {
    silent: bool,
    dir: Option<PathBuf>,
    autostart: Option<bool>,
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
    "Microphone Utilities Setup\n\
     \n\
     Usage: microphone-utilities-setup.exe [options]\n\
     \n\
     Options:\n\
       /S, --silent             Install without prompts (no auto-start/desktop shortcut)\n\
       /DIR=<path>, --dir <path> Install directory (default: %LOCALAPPDATA%\\Programs\\Microphone Utilities)\n\
       /NOUI, --no-ui           Use console prompts instead of the graphical setup window\n\
       /AUTOSTART, --autostart  Enable per-user logon auto-start\n\
       /NOAUTOSTART             Do not enable auto-start (silent default)\n\
       /DESKTOP, --desktop      Create a Desktop shortcut\n\
       /NODESKTOP               Do not create a Desktop shortcut (silent default)\n\
       /STARTMENU, --start-menu Create a Start Menu shortcut (interactive default)\n\
       /NOSTARTMENU, --no-start-menu  Skip the Start Menu shortcut\n\
       /NOADDREMOVE             Do not register in Apps & Features\n\
       /?, --help, -h           Show this help"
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
            "/autostart" | "--autostart" => o.autostart = Some(true),
            "/noautostart" | "--no-autostart" => o.autostart = Some(false),
            "/desktop" | "--desktop" => o.desktop = Some(true),
            "/nodesktop" | "--no-desktop" => o.desktop = Some(false),
            "/startmenu" | "--start-menu" => o.start_menu = Some(true),
            "/nostartmenu" | "--no-start-menu" => o.start_menu = Some(false),
            "/noaddremove" | "--no-add-remove" => o.no_add_remove = true,
            "/noui" | "--no-ui" => o.no_ui = true,
            "/dir" | "--dir" | "/d" => {
                let v = take_next(&mut i, raw)?;
                if v.trim().is_empty() {
                    bail!("install directory cannot be empty");
                }
                o.dir = Some(PathBuf::from(v));
            }
            _ if lower.starts_with("--dir=") || lower.starts_with("/dir=") || lower.starts_with("/d=") => {
                let (_, v) = raw.split_once('=').unwrap();
                if v.trim().is_empty() {
                    bail!("install directory cannot be empty");
                }
                o.dir = Some(PathBuf::from(v.trim_matches('"')));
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
                "could not replace {} ({e}); is Microphone Utilities still running? Stop it with `microphone-utilities send quit` and try again",
                dest.display()
            ));
        }
    }
    if let Err(e) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(anyhow!(
            "failed to install {}: {e}; is Microphone Utilities still running?",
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

fn batch_escape_path(path: &Path) -> String {
    path.to_string_lossy().replace('%', "%%")
}

#[derive(Debug, Clone, PartialEq)]
struct WizardResult {
    cancelled: bool,
    dir: Option<PathBuf>,
    autostart: bool,
    desktop: bool,
    start_menu: bool,
}

fn wizard_script(
    default_dir: &Path,
    initial_dir: &Path,
    autostart: bool,
    desktop: bool,
    start_menu: bool,
) -> String {
    let script = r#"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
$default_install = __DEFAULT_DIR__
$script:result = $null

function Show-NewFolderDialog([string]$base) {
  $dlg = New-Object System.Windows.Forms.Form
  $dlg.Text = 'New folder'
  $dlg.StartPosition = 'CenterParent'
  $dlg.Size = New-Object System.Drawing.Size(430, 170)
  $dlg.FormBorderStyle = 'FixedDialog'
  $dlg.MaximizeBox = $false
  $dlg.MinimizeBox = $false
  $dlg.Font = New-Object System.Drawing.Font('Segoe UI', 10)
  $label = New-Object System.Windows.Forms.Label
  $label.Text = 'Folder name (created inside the selected folder):'
  $label.Location = New-Object System.Drawing.Point(16, 16)
  $label.AutoSize = $true
  $dlg.Controls.Add($label)
  $box = New-Object System.Windows.Forms.TextBox
  $box.Location = New-Object System.Drawing.Point(16, 46)
  $box.Size = New-Object System.Drawing.Size(380, 26)
  $dlg.Controls.Add($box)
  $ok = New-Object System.Windows.Forms.Button
  $ok.Text = 'Create'
  $ok.Location = New-Object System.Drawing.Point(224, 88)
  $ok.Size = New-Object System.Drawing.Size(82, 30)
  $ok.DialogResult = [System.Windows.Forms.DialogResult]::OK
  $dlg.Controls.Add($ok)
  $cancel = New-Object System.Windows.Forms.Button
  $cancel.Text = 'Cancel'
  $cancel.Location = New-Object System.Drawing.Point(314, 88)
  $cancel.Size = New-Object System.Drawing.Size(82, 30)
  $cancel.DialogResult = [System.Windows.Forms.DialogResult]::Cancel
  $dlg.Controls.Add($cancel)
  $dlg.AcceptButton = $ok
  $dlg.CancelButton = $cancel
  if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    return $box.Text.Trim()
  }
  return $null
}

$form = New-Object System.Windows.Forms.Form
$form.Text = 'Microphone Utilities v__VERSION__ Setup'
$form.StartPosition = 'CenterScreen'
$form.ClientSize = New-Object System.Drawing.Size(620, 420)
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.Font = New-Object System.Drawing.Font('Segoe UI', 10)

$title = New-Object System.Windows.Forms.Label
$title.Text = 'Microphone Utilities v__VERSION__ Setup'
$title.Font = New-Object System.Drawing.Font('Segoe UI', 16, [System.Drawing.FontStyle]::Bold)
$title.Location = New-Object System.Drawing.Point(24, 20)
$title.AutoSize = $true
$form.Controls.Add($title)

$desc = New-Object System.Windows.Forms.Label
$desc.Text = 'Choose the folder where Microphone Utilities will be installed. Browse with Explorer, or create a new folder here and select it.'
$desc.Location = New-Object System.Drawing.Point(24, 60)
$desc.Size = New-Object System.Drawing.Size(572, 42)
$form.Controls.Add($desc)

$pathLabel = New-Object System.Windows.Forms.Label
$pathLabel.Text = 'Install folder:'
$pathLabel.Location = New-Object System.Drawing.Point(24, 112)
$pathLabel.AutoSize = $true
$form.Controls.Add($pathLabel)

$pathBox = New-Object System.Windows.Forms.TextBox
$pathBox.Location = New-Object System.Drawing.Point(24, 138)
$pathBox.Size = New-Object System.Drawing.Size(440, 26)
$pathBox.Text = __INITIAL_DIR__
$form.Controls.Add($pathBox)

$browse = New-Object System.Windows.Forms.Button
$browse.Text = 'Browse...'
$browse.Location = New-Object System.Drawing.Point(474, 136)
$browse.Size = New-Object System.Drawing.Size(122, 30)
$form.Controls.Add($browse)

$newFolder = New-Object System.Windows.Forms.Button
$newFolder.Text = 'New folder...'
$newFolder.Location = New-Object System.Drawing.Point(474, 174)
$newFolder.Size = New-Object System.Drawing.Size(122, 30)
$form.Controls.Add($newFolder)

$hint = New-Object System.Windows.Forms.Label
$hint.Text = 'Browse opens the Windows folder picker with Explorer and a New Folder button. New folder... creates a folder inside the selected path and selects it.'
$hint.Location = New-Object System.Drawing.Point(24, 212)
$hint.Size = New-Object System.Drawing.Size(572, 36)
$hint.ForeColor = [System.Drawing.Color]::DimGray
$form.Controls.Add($hint)

$autoBox = New-Object System.Windows.Forms.CheckBox
$autoBox.Text = 'Start automatically when I sign in to Windows'
$autoBox.Location = New-Object System.Drawing.Point(24, 260)
$autoBox.AutoSize = $true
$autoBox.Checked = __AUTOSTART__
$form.Controls.Add($autoBox)

$deskBox = New-Object System.Windows.Forms.CheckBox
$deskBox.Text = 'Create a Desktop shortcut'
$deskBox.Location = New-Object System.Drawing.Point(24, 290)
$deskBox.AutoSize = $true
$deskBox.Checked = __DESKTOP__
$form.Controls.Add($deskBox)

$startBox = New-Object System.Windows.Forms.CheckBox
$startBox.Text = 'Create a Start Menu shortcut'
$startBox.Location = New-Object System.Drawing.Point(24, 320)
$startBox.AutoSize = $true
$startBox.Checked = __STARTMENU__
$form.Controls.Add($startBox)

$installBtn = New-Object System.Windows.Forms.Button
$installBtn.Text = 'Install'
$installBtn.Location = New-Object System.Drawing.Point(414, 366)
$installBtn.Size = New-Object System.Drawing.Size(90, 32)
$form.Controls.Add($installBtn)

$cancelBtn = New-Object System.Windows.Forms.Button
$cancelBtn.Text = 'Cancel'
$cancelBtn.Location = New-Object System.Drawing.Point(512, 366)
$cancelBtn.Size = New-Object System.Drawing.Size(84, 32)
$cancelBtn.DialogResult = [System.Windows.Forms.DialogResult]::Cancel
$form.Controls.Add($cancelBtn)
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
  $base = $pathBox.Text.Trim()
  if (-not $base) { $base = $default_install }
  try {
    $base = [System.IO.Path]::GetFullPath($base)
    [System.IO.Directory]::CreateDirectory($base) | Out-Null
  } catch {
    [System.Windows.Forms.MessageBox]::Show("Could not open the current folder:`n$($_.Exception.Message)", 'Microphone Utilities Setup') | Out-Null
    return
  }
  $name = Show-NewFolderDialog $base
  if (-not $name) { return }
  if ($name.IndexOfAny([System.IO.Path]::GetInvalidFileNameChars()) -ge 0 -or $name -eq '.' -or $name -eq '..') {
    [System.Windows.Forms.MessageBox]::Show('Enter a valid folder name (no \ / : * ? " < > | characters).', 'Microphone Utilities Setup') | Out-Null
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

$installBtn.Add_Click({
  $dir = $pathBox.Text.Trim().Trim('"')
  if (-not $dir) {
    [System.Windows.Forms.MessageBox]::Show('Choose an install folder.', 'Microphone Utilities Setup') | Out-Null
    return
  }
  try {
    $full = [System.IO.Path]::GetFullPath($dir)
  } catch {
    [System.Windows.Forms.MessageBox]::Show('Enter a valid folder path.', 'Microphone Utilities Setup') | Out-Null
    return
  }
  if ([System.IO.File]::Exists($full)) {
    [System.Windows.Forms.MessageBox]::Show('The selected path is a file, not a folder.', 'Microphone Utilities Setup') | Out-Null
    return
  }
  $script:result = @{
    cancelled = $false
    dir = $full
    autostart = $autoBox.Checked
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
  Write-Output "AUTOSTART=$(if ($script:result.autostart) { '1' } else { '0' })"
  Write-Output "DESKTOP=$(if ($script:result.desktop) { '1' } else { '0' })"
  Write-Output "STARTMENU=$(if ($script:result.startmenu) { '1' } else { '0' })"
}
"#;
    let ps_lit = |p: &Path| format!("'{}'", ps_escape(&p.to_string_lossy()));
    let ps_bool = |b: bool| if b { "$true" } else { "$false" };
    script
        .replace("__VERSION__", env!("CARGO_PKG_VERSION"))
        .replace("__DEFAULT_DIR__", &ps_lit(default_dir))
        .replace("__INITIAL_DIR__", &ps_lit(initial_dir))
        .replace("__AUTOSTART__", ps_bool(autostart))
        .replace("__DESKTOP__", ps_bool(desktop))
        .replace("__STARTMENU__", ps_bool(start_menu))
}

fn parse_wizard_output(output: &str) -> Option<WizardResult> {
    let mut cancelled = false;
    let mut dir = None;
    let mut autostart = false;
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
        } else if let Some(v) = line.strip_prefix("AUTOSTART=") {
            autostart = v.trim() == "1";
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
        autostart,
        desktop,
        start_menu,
    })
}

#[cfg(windows)]
fn run_setup_wizard(
    default_dir: &Path,
    initial_dir: &Path,
    autostart: bool,
    desktop: bool,
    start_menu: bool,
) -> Result<Option<WizardResult>> {
    use std::os::windows::process::CommandExt;
    let script = wizard_script(default_dir, initial_dir, autostart, desktop, start_menu);
    let temp = std::env::temp_dir();
    let path = temp.join(format!("microphone-utilities-setup-{}.ps1", std::process::id()));
    let mut contents = String::from("\u{feff}");
    contents.push_str(&script);
    std::fs::write(&path, contents)
        .with_context(|| format!("failed to write setup wizard script {}", path.display()))?;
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
    match output {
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

fn uninstall_script(install_dir: &Path) -> String {
    let dir = batch_escape_path(install_dir);
    // The PowerShell snippet runs inside a .cmd line, so `%` must also be
    // doubled for cmd's environment expansion before PowerShell sees it.
    let ps_dir = ps_escape(&batch_escape_path(install_dir));
    format!(
        "@echo off\r\n\
         setlocal\r\n\
         cd /d \"%TEMP%\"\r\n\
         set \"MODE=ask\"\r\n\
         if /I \"%~1\"==\"/S\" set \"MODE=remove\"\r\n\
         if /I \"%~1\"==\"/SILENT\" set \"MODE=remove\"\r\n\
         if /I \"%~1\"==\"--silent\" set \"MODE=remove\"\r\n\
         if /I \"%~1\"==\"/REMOVE\" set \"MODE=remove\"\r\n\
         if /I \"%~1\"==\"--remove-files\" set \"MODE=remove\"\r\n\
         if /I \"%~1\"==\"/KEEP\" set \"MODE=keep\"\r\n\
         if /I \"%~1\"==\"--keep-files\" set \"MODE=keep\"\r\n\
         if not exist \"{dir}\\microphone-utilities.exe\" goto :fallback\r\n\
         if \"%MODE%\"==\"remove\" goto :run_remove\r\n\
         if \"%MODE%\"==\"keep\" goto :run_keep\r\n\
         \"{dir}\\microphone-utilities.exe\" --uninstall\r\n\
         if not errorlevel 1 goto :done\r\n\
         goto :fallback\r\n\
         :run_remove\r\n\
         \"{dir}\\microphone-utilities.exe\" --uninstall --remove-files\r\n\
         if not errorlevel 1 goto :done\r\n\
         goto :fallback\r\n\
         :run_keep\r\n\
         \"{dir}\\microphone-utilities.exe\" --uninstall --keep-files\r\n\
         if not errorlevel 1 goto :done\r\n\
         :fallback\r\n\
         echo The app executable could not run uninstall; removing startup, registration, and shortcuts directly.\r\n\
         reg delete \"{RUN_KEY}\" /v \"{RUN_VALUE}\" /f >nul 2>&1\r\n\
         reg delete \"{UNINSTALL_KEY}\" /f >nul 2>&1\r\n\
         powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \"Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath('Programs')) 'Microphone Utilities.lnk') -Force -ErrorAction SilentlyContinue; Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Microphone Utilities.lnk') -Force -ErrorAction SilentlyContinue; Remove-Item -LiteralPath (Join-Path $env:APPDATA 'Microphone Utilities\\Microphone Utilities\\config\\autostart-hidden.vbs') -Force -ErrorAction SilentlyContinue\" >nul 2>&1\r\n\
         if \"%MODE%\"==\"keep\" goto :kept\r\n\
         echo Removed Microphone Utilities. Your voice profile and settings were kept.\r\n\
         start \"\" /b powershell -NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -Command \"Start-Sleep -Milliseconds 500; for ($i = 0; $i -lt 60; $i++) {{ if (-not (Test-Path -LiteralPath '{ps_dir}')) {{ break }}; Remove-Item -LiteralPath '{ps_dir}' -Recurse -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 500 }}\" >nul 2>&1\r\n\
         goto :done\r\n\
         :kept\r\n\
         echo Removed Microphone Utilities shortcuts, startup entry, and registration. Program files were kept in the install folder.\r\n\
         :done\r\n\
         exit /b 0\r\n"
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

fn enable_autostart(exe: &Path) -> Result<()> {
    // Ensure the feature segment is installed, then create the hidden VBS/Run entry.
    let _ = hidden_command(&exe.to_string_lossy())
        .args(["features", "install", "autostart"])
        .output()
        .with_context(|| format!("failed to run {}", exe.display()))?;
    let out = hidden_command(&exe.to_string_lossy())
        .arg("--install-autostart")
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
    #[allow(unused_mut)]
    let mut wizard: Option<WizardResult> = None;
    #[cfg(windows)]
    if !opts.silent && !opts.no_ui {
        let default_dir = default_install_dir()?;
        wizard = run_setup_wizard(
            &default_dir,
            opts.dir.as_deref().unwrap_or(&default_dir),
            opts.autostart.unwrap_or(false),
            opts.desktop.unwrap_or(false),
            opts.start_menu.unwrap_or(true),
        )?;
        if wizard.as_ref().map(|w| w.cancelled).unwrap_or(false) {
            println!("Installation cancelled.");
            return Ok(());
        }
    }
    let console_interactive = !opts.silent && (opts.no_ui || wizard.is_none());
    let install_dir = if let Some(w) = &wizard {
        w.dir
            .clone()
            .ok_or_else(|| anyhow!("setup wizard did not return an install directory"))?
    } else if let Some(d) = &opts.dir {
        d.clone()
    } else {
        default_install_dir()?
    };
    if install_dir.exists() && !install_dir.is_dir() {
        bail!(
            "install path exists and is not a directory: {}",
            install_dir.display()
        );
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

    let autostart = opts
        .autostart
        .or_else(|| wizard.as_ref().map(|w| w.autostart))
        .unwrap_or_else(|| console_interactive && prompt_yes_no("Start automatically at Windows logon?", false));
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
    let exe_path = install_dir.join("microphone-utilities.exe");
    write_install_file(&exe_path, &exe_bytes)?;
    let mut installed_docs = Vec::new();
    for doc in ["README.md", "LICENSE"] {
        if let Some(data) = files.remove(doc) {
            write_install_file(&install_dir.join(doc), &data)?;
            installed_docs.push(doc);
        }
    }
    let uninstall_path = install_dir.join("uninstall.cmd");
    std::fs::write(&uninstall_path, uninstall_script(&install_dir))
        .with_context(|| format!("failed to write {}", uninstall_path.display()))?;
    let marker_path = install_dir.join(INSTALL_MARKER);
    std::fs::write(&marker_path, format!("{}\n", version))
        .with_context(|| format!("failed to write {}", marker_path.display()))?;

    if start_menu {
        create_shortcut("Programs", &exe_path, "", &install_dir)
            .context("failed to create Start Menu shortcut")?;
    }
    if desktop {
        create_shortcut("Desktop", &exe_path, "", &install_dir)
            .context("failed to create Desktop shortcut")?;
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
            + std::fs::metadata(&uninstall_path).map(|m| m.len()).unwrap_or(0)
            + std::fs::metadata(&marker_path).map(|m| m.len()).unwrap_or(0);
        let estimated_kb = (size_bytes / 1024).max(1);
        reg_add(UNINSTALL_KEY, "DisplayName", "REG_SZ", "Microphone Utilities")?;
        reg_add(UNINSTALL_KEY, "DisplayVersion", "REG_SZ", version)?;
        reg_add(UNINSTALL_KEY, "Publisher", "REG_SZ", "Microphone Utilities")?;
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
    }

    if autostart {
        if let Err(e) = enable_autostart(&exe_path) {
            eprintln!(
                "Warning: Microphone Utilities was installed at {}, but enabling logon auto-start failed: {:#}",
                install_dir.display(),
                e
            );
            eprintln!("You can enable it later with `\"{}\" --install-autostart` (after installing the autostart feature).", exe_path.display());
            return Err(e.context("auto-start setup failed"));
        }
    }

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
    println!(
        "  logon auto-start: {}",
        if autostart { "enabled" } else { "not enabled" }
    );
    if !opts.no_add_remove {
        println!("  Uninstall: Windows Settings > Apps > Installed apps, or run {}", uninstall_path.display());
    }
    println!("Launch Microphone Utilities from the Start Menu or Desktop shortcut to open the app window, or run `microphone-utilities enroll` to train your voice profile.");

    #[cfg(windows)]
    if wizard.is_some() && !opts.silent {
        show_message(
            "Microphone Utilities Setup",
            &format!(
                "Microphone Utilities v{} was installed to:\n{}\n\nLaunch it from the Start Menu or Desktop shortcut to open the app window.\n\nStart Menu shortcut: {}\nDesktop shortcut: {}\nStart at sign-in: {}",
                version,
                install_dir.display(),
                if start_menu { "yes" } else { "no" },
                if desktop { "yes" } else { "no" },
                if autostart { "yes" } else { "no" }
            ),
            false,
        );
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
        assert_eq!(opts.autostart, Some(true));
        assert_eq!(opts.start_menu, Some(false));
        assert_eq!(opts.desktop, None);
        assert!(!opts.no_ui);

        let opts = parse_args(&["/DIR=C:\\MU".into(), "/NODESKTOP".into(), "/NOUI".into()]).unwrap();
        assert_eq!(opts.dir, Some(PathBuf::from(r"C:\MU")));
        assert_eq!(opts.desktop, Some(false));
        assert!(opts.no_ui);
        assert!(parse_args(&["/bogus".into()]).is_err());
    }

    #[test]
    fn wizard_script_has_folder_browser_and_new_folder() {
        let script = wizard_script(
            Path::new(r"C:\Users\Test User\AppData\Local\Programs\Microphone Utilities"),
            Path::new(r"C:\Custom O'Brien"),
            true,
            false,
            true,
        );
        assert!(script.contains("FolderBrowserDialog"));
        assert!(script.contains("ShowNewFolderButton = $true"));
        assert!(script.contains("New folder..."));
        assert!(script.contains("CreateDirectory($target)"));
        assert!(script.contains(r"C:\Custom O''Brien"));
        assert!(script.contains("$autoBox.Checked = $true"));
        assert!(script.contains("$deskBox.Checked = $false"));
        assert!(script.contains("$startBox.Checked = $true"));
        assert!(script.contains(&format!(
            "Microphone Utilities v{} Setup",
            env!("CARGO_PKG_VERSION")
        )));
        assert!(!script.contains("__VERSION__"));
        assert!(!script.contains("__DEFAULT_DIR__"));
        assert!(!script.contains("__INITIAL_DIR__"));
    }

    #[test]
    fn parses_wizard_output() {
        let out = "noise\r\nDIR=C:\\Users\\Test User\\New App\r\nAUTOSTART=1\r\nDESKTOP=0\r\nSTARTMENU=1\r\n";
        let r = parse_wizard_output(out).unwrap();
        assert!(!r.cancelled);
        assert_eq!(r.dir, Some(PathBuf::from(r"C:\Users\Test User\New App")));
        assert!(r.autostart);
        assert!(!r.desktop);
        assert!(r.start_menu);
        let c = parse_wizard_output("CANCELLED=1\r\n").unwrap();
        assert!(c.cancelled);
        assert!(parse_wizard_output("").is_none());
    }

    #[test]
    fn uninstall_script_removes_metadata_and_schedules_cleanup() {
        let script = uninstall_script(Path::new(r"C:\Users\Test User\AppData\Local\Programs\Microphone Utilities"));
        assert!(script.contains("cd /d \"%TEMP%\""));
        assert!(script.contains(r#""C:\Users\Test User\AppData\Local\Programs\Microphone Utilities\microphone-utilities.exe" --uninstall"#));
        assert!(script.contains("--uninstall --remove-files"));
        assert!(script.contains("--uninstall --keep-files"));
        assert!(script.contains("if /I \"%~1\"==\"/S\" set \"MODE=remove\""));
        assert!(script.contains("if /I \"%~1\"==\"/KEEP\" set \"MODE=keep\""));
        assert!(script.contains("if \"%MODE%\"==\"keep\" goto :kept"));
        assert!(script.contains("goto :fallback"));
        assert!(script.contains("reg delete \"HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\""));
        assert!(script.contains("Remove-Item -LiteralPath 'C:\\Users\\Test User\\AppData\\Local\\Programs\\Microphone Utilities' -Recurse"));
        assert!(script.contains("autostart-hidden.vbs"));
        assert!(script.contains("for ($i = 0; $i -lt 60; $i++)"));
        assert!(script.contains(":done"));
        // Paths containing `%` are doubled for both cmd and PowerShell quoting.
        let percent_script = uninstall_script(Path::new(r"C:\Users\A%T\App Data\Micro'phone Utilities"));
        assert!(percent_script.contains(r"C:\Users\A%%T\App Data\Micro''phone Utilities"));
        assert!(!percent_script.contains(r"A%T"));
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
}
