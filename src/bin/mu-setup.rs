//! Windows self-extracting setup executable for Microphone Utilities.
//!
//! The compiled stub is post-processed at release time by appending a payload
//! bundle plus a 24-byte footer (bundle length, CRC32, magic). At runtime the
//! setup program reads its own executable, verifies the bundle CRC, extracts
//! `microphone-utilities.exe`, `README.md`, and `LICENSE` into a per-user
//! install directory, creates shortcuts/uninstall metadata, and optionally
//! enables the hidden logon auto-start entry.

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
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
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

fn uninstall_script(install_dir: &Path) -> String {
    let dir = batch_escape_path(install_dir);
    // The PowerShell snippet runs inside a .cmd line, so `%` must also be
    // doubled for cmd's environment expansion before PowerShell sees it.
    let ps_dir = ps_escape(&batch_escape_path(install_dir));
    format!(
        "@echo off\r\n\
         setlocal\r\n\
         if exist \"{dir}\\microphone-utilities.exe\" \"{dir}\\microphone-utilities.exe\" send quit >nul 2>&1\r\n\
         reg delete \"{RUN_KEY}\" /v \"{RUN_VALUE}\" /f >nul 2>&1\r\n\
         reg delete \"{UNINSTALL_KEY}\" /f >nul 2>&1\r\n\
         powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \"Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath('Programs')) 'Microphone Utilities.lnk') -Force -ErrorAction SilentlyContinue; Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Microphone Utilities.lnk') -Force -ErrorAction SilentlyContinue; Remove-Item -LiteralPath (Join-Path $env:APPDATA 'Microphone Utilities\\Microphone Utilities\\config\\autostart-hidden.vbs') -Force -ErrorAction SilentlyContinue\"\r\n\
         echo Removed Microphone Utilities. Your voice profile and settings were kept.\r\n\
         start \"\" /b powershell -NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -Command \"for ($i = 0; $i -lt 60; $i++) {{ if (-not (Test-Path -LiteralPath '{ps_dir}')) {{ break }}; Remove-Item -LiteralPath '{ps_dir}' -Recurse -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 500 }}\"\r\n\
         exit /b 0\r\n"
    )
}

fn enable_autostart(exe: &Path) -> Result<()> {
    // Ensure the feature segment is installed, then create the hidden VBS/Run entry.
    let _ = Command::new(exe)
        .args(["features", "install", "autostart"])
        .output()
        .with_context(|| format!("failed to run {}", exe.display()))?;
    let out = Command::new(exe)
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
    let install_dir = match &opts.dir {
        Some(d) => d.clone(),
        None => default_install_dir()?,
    };
    if install_dir.exists() && !install_dir.is_dir() {
        bail!(
            "install path exists and is not a directory: {}",
            install_dir.display()
        );
    }

    let version = env!("CARGO_PKG_VERSION");
    let interactive = !opts.silent;
    if interactive {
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
        .unwrap_or_else(|| interactive && prompt_yes_no("Start automatically at Windows logon?", false));
    let desktop = opts
        .desktop
        .unwrap_or_else(|| interactive && prompt_yes_no("Create a Desktop shortcut?", false));
    let start_menu = opts
        .start_menu
        .unwrap_or_else(|| !interactive || prompt_yes_no("Create a Start Menu shortcut?", true));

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

    if start_menu {
        create_shortcut("Programs", &exe_path, "--mode tray", &install_dir)
            .context("failed to create Start Menu shortcut")?;
    }
    if desktop {
        create_shortcut("Desktop", &exe_path, "--mode tray", &install_dir)
            .context("failed to create Desktop shortcut")?;
    }

    if !opts.no_add_remove {
        let dir_s = install_dir.to_string_lossy();
        let uninstall_string = format!("cmd /c \"\"{}\\uninstall.cmd\"\"", dir_s);
        reg_add(UNINSTALL_KEY, "DisplayName", "REG_SZ", "Microphone Utilities")?;
        reg_add(UNINSTALL_KEY, "DisplayVersion", "REG_SZ", version)?;
        reg_add(UNINSTALL_KEY, "Publisher", "REG_SZ", "Microphone Utilities")?;
        reg_add(UNINSTALL_KEY, "InstallLocation", "REG_SZ", &dir_s)?;
        reg_add(
            UNINSTALL_KEY,
            "DisplayIcon",
            "REG_SZ",
            &exe_path.to_string_lossy(),
        )?;
        reg_add(UNINSTALL_KEY, "UninstallString", "REG_SZ", &uninstall_string)?;
        reg_add(UNINSTALL_KEY, "QuietUninstallString", "REG_SZ", &uninstall_string)?;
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
        if start_menu { "created (tray mode)" } else { "skipped" }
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
    println!("Run `microphone-utilities enroll` (or launch the Start Menu shortcut) to train your voice profile.");
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("Setup error: {:#}", e);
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

        let opts = parse_args(&["/DIR=C:\\MU".into(), "/NODESKTOP".into()]).unwrap();
        assert_eq!(opts.dir, Some(PathBuf::from(r"C:\MU")));
        assert_eq!(opts.desktop, Some(false));
        assert!(parse_args(&["/bogus".into()]).is_err());
    }

    #[test]
    fn uninstall_script_removes_metadata_and_schedules_cleanup() {
        let script = uninstall_script(Path::new(r"C:\Users\Test User\AppData\Local\Programs\Microphone Utilities"));
        assert!(script.contains("send quit"));
        assert!(script.contains("reg delete \"HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\""));
        assert!(script.contains("Remove-Item -LiteralPath 'C:\\Users\\Test User\\AppData\\Local\\Programs\\Microphone Utilities' -Recurse"));
        assert!(script.contains("autostart-hidden.vbs"));
        assert!(script.contains("for ($i = 0; $i -lt 60; $i++)"));
        // Paths containing `%` are doubled for both cmd and PowerShell quoting.
        let percent_script = uninstall_script(Path::new(r"C:\Users\A%T\App Data\Micro'phone Utilities"));
        assert!(percent_script.contains(r"C:\Users\A%%T\App Data\Micro''phone Utilities"));
        assert!(!percent_script.contains(r"A%T"));
    }
}
