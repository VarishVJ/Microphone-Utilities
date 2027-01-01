//! Self-uninstall support for installed Windows copies.
//!
//! `microphone-utilities --uninstall` stops a running processor, removes the
//! auto-start entry, Apps & Features registration, shortcuts, hidden launcher,
//! and staged update files, then schedules removal of the install directory
//! from a helper script placed in the temp directory (so the installer directory
//! is never the current working directory). User profile, settings, feature
//! state, and noise profiles are preserved.

use anyhow::{anyhow, Result};
use std::path::Path;

#[cfg(any(windows, test))]
pub const UNINSTALL_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Microphone Utilities";

const INSTALL_MARKER: &str = ".mu-install";

/// Only delete the program folder when it has the dedicated `.mu-install`
/// marker written by the setup EXE or MSI. An unrelated `uninstall.cmd` in a
/// portable folder is not proof of an installation.
#[cfg(any(windows, test))]
pub fn is_installed_dir(dir: &Path) -> bool {
    dir.join(INSTALL_MARKER).is_file()
}

#[cfg(any(windows, test))]
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// PowerShell helper that waits for the uninstaller process to exit, then
/// removes the install directory with retries and deletes itself.
#[cfg(any(windows, test))]
pub fn cleanup_script(install_dir: &Path, wait_pid: u32, script_path: &Path) -> String {
    let mut s = String::new();
    s.push('\u{feff}');
    s.push_str("$ErrorActionPreference = 'SilentlyContinue'\r\n");
    s.push_str(&format!("$waitPid = {}\r\n", wait_pid));
    s.push_str("for ($i = 0; $i -lt 900; $i++) { if (-not (Get-Process -Id $waitPid -ErrorAction SilentlyContinue)) { break }; Start-Sleep -Milliseconds 100 }\r\n");
    // Give the calling PowerShell/cmd.exe time to finish before the folder disappears.
    s.push_str("Start-Sleep -Milliseconds 2500\r\n");
    let marker_text = std::fs::read_to_string(install_dir.join(INSTALL_MARKER))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    s.push_str(&format!(
        "$dir = {}\r\n",
        ps_quote(&install_dir.to_string_lossy())
    ));
    s.push_str(&format!(
        "$marker = {}\r\n",
        ps_quote(&marker_text)
    ));
    s.push_str("for ($i = 0; $i -lt 240; $i++) {\r\n");
    s.push_str("  if (-not (Test-Path -LiteralPath $dir)) { break }\r\n");
    // Stop leftover app processes (window/tray helper) that still run from the
    // install folder, so Windows can release their files before removal.
    s.push_str("  Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($dir + '\\', [System.StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue };\r\n");
    // Stop when the folder no longer holds the same installation (for example
    // a reinstall happened while cleanup was waiting).
    s.push_str("  $current = (Get-Content -LiteralPath (Join-Path $dir '.mu-install') -Raw -ErrorAction SilentlyContinue);\r\n");
    s.push_str("  if ($null -eq $current -or $current.Trim() -ne $marker) { break }\r\n");
    s.push_str("  Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue\r\n");
    s.push_str("  Start-Sleep -Milliseconds 250\r\n");
    s.push_str("}\r\n");
    s.push_str(&format!(
        "Remove-Item -LiteralPath {} -Force -ErrorAction SilentlyContinue\r\n",
        ps_quote(&script_path.to_string_lossy())
    ));
    s
}

#[cfg(windows)]
fn hidden_command(program: &str, args: &[String]) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Find the Windows Installer product code for an MSI-installed copy whose
/// install folder matches `dir` (or whose InstallLocation is missing).
#[cfg(windows)]
fn find_msi_product_code(dir: &Path) -> Option<String> {
    let dir_s = dir.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$d = '{dir_s}'.TrimEnd('\\'); Get-ChildItem 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall' -ErrorAction SilentlyContinue | ForEach-Object {{ $p = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue; if ($p.DisplayName -eq 'Microphone Utilities' -and $p.WindowsInstaller -eq 1) {{ $loc = [string]$p.InstallLocation; if ([string]::IsNullOrWhiteSpace($loc) -or $loc.TrimEnd('\\') -ieq $d) {{ $_.PSChildName }} }} }} | Select-Object -First 1"
    );
    let out = hidden_command(
        "powershell",
        &[
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-Command".to_string(),
            script,
        ],
    )
    .output()
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let code = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if code.len() >= 38
        && code.starts_with('{')
        && code.ends_with('}')
        && code
            .trim_matches(['{', '}'])
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '-')
    {
        Some(code)
    } else {
        None
    }
}

#[cfg(windows)]
fn remove_uninstall_key() {
    let _ = hidden_command(
        "reg",
        &[
            "delete".to_string(),
            UNINSTALL_KEY.to_string(),
            "/f".to_string(),
        ],
    )
    .output();
}

#[cfg(windows)]
fn remove_shortcuts(exe: &Path) {
    // Only remove shortcuts that point at this installation's executable, so
    // an unrelated shortcut (for example from an MSI install in another folder)
    // is never touched.
    let exe_s = exe.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference='SilentlyContinue'; $ws = New-Object -ComObject WScript.Shell; \
        foreach ($f in @((Join-Path ([Environment]::GetFolderPath('Programs')) 'Microphone Utilities.lnk'), (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Microphone Utilities.lnk'))) {{ \
          if (Test-Path -LiteralPath $f) {{ \
            $s = $ws.CreateShortcut($f); \
            if ($s.TargetPath -ieq '{exe_s}') {{ Remove-Item -LiteralPath $f -Force -ErrorAction SilentlyContinue }} \
          }} \
        }}"
    );
    let _ = hidden_command(
        "powershell",
        &[
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-Command".to_string(),
            script,
        ],
    )
    .output();
}

/// What `--uninstall` should do with the installed program folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveMode {
    /// Ask with a native Windows dialog when running from an installed copy.
    Ask,
    /// Delete the installed program folder after the uninstaller exits.
    Remove,
    /// Keep the program files; remove only shortcuts, startup, and registration.
    Keep,
}

#[cfg(windows)]
enum AskChoice {
    Remove,
    Keep,
    Cancel,
}

/// Native Windows Yes/No/Cancel prompt for choosing whether the program files
/// are deleted. Yes removes the folder; No keeps it; Cancel aborts.
#[cfg(windows)]
fn ask_remove_choice(install_dir: &Path) -> AskChoice {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDNO, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND,
        MB_TOPMOST, MB_YESNOCANCEL,
    };
    let text = format!(
        "Remove Microphone Utilities?\n\nProgram folder:\n{}\n\nYes: remove the program folder and installed files.\nNo: keep the program files and remove only shortcuts, startup, and Windows registration.\nCancel: stop the uninstall.\n\nYour voice profile, settings, feature state, and noise profiles are always kept.",
        install_dir.display()
    );
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let body = wide(&text);
    let caption = wide("Uninstall Microphone Utilities");
    let result = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            caption.as_ptr(),
            MB_YESNOCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND,
        )
    };
    match result {
        IDYES => AskChoice::Remove,
        IDNO => AskChoice::Keep,
        _ => AskChoice::Cancel,
    }
}

/// Stop the live processor (via IPC), remove registration/shortcuts/startup
/// entries, and optionally schedule deletion of the installed files after this
/// process exits. User profile, settings, feature state, and noise profiles are
/// always preserved.
pub fn run(profile_path: &Path, mode: RemoveMode) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = (profile_path, mode);
        Err(anyhow!("--uninstall is only supported on Windows"))
    }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| anyhow!("failed to locate current executable: {e}"))?;
        let install_dir = exe
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| anyhow!("could not determine the install directory"))?;
        let installed = is_installed_dir(&install_dir);
        let msi_code = find_msi_product_code(&install_dir);

        // Portable copies have no installation marker and no MSI registration:
        // never touch shared registrations, shortcuts, startup, or staged
        // updates from a portable folder.
        if !installed && msi_code.is_none() {
            println!(
                "Microphone Utilities is running from a portable copy at {}. No installed copy or shared registration was found, so no files or shortcuts were removed.",
                install_dir.display()
            );
            return Ok(());
        }

        if let Some(product_code) = msi_code {
            let remove = match mode {
                RemoveMode::Ask => match ask_remove_choice(&install_dir) {
                    AskChoice::Remove => true,
                    AskChoice::Keep => false,
                    AskChoice::Cancel => {
                        println!("Uninstall cancelled. Nothing was changed.");
                        return Ok(());
                    }
                },
                RemoveMode::Remove => true,
                RemoveMode::Keep => false,
            };
            if !remove {
                let _ = crate::autostart::uninstall_silent();
                crate::update::discard_pending(profile_path);
                println!("Removed startup entry and staged updates. Program files and Windows Installer registration were kept.");
                println!("To remove the MSI installation, use Settings > Apps > Installed apps > Microphone Utilities > Uninstall.");
                return Ok(());
            }
            // Stop the live processor and wait for its mutex before MSI removal.
            let _ = crate::ipc::stop_processor(profile_path, std::time::Duration::from_secs(8));
            let mut guard = None;
            for _ in 0..50 {
                if let Ok(Some(g)) = crate::instance::acquire(crate::instance::INSTANCE_MUTEX_NAME) {
                    guard = Some(g);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            if guard.is_none() {
                return Err(anyhow!(
                    "Microphone Utilities is still running; uninstall was aborted. Close the app window and tray icon, stop the processor, and try again."
                ));
            }
            let out = hidden_command(
                "msiexec",
                &[
                    "/x".to_string(),
                    product_code.clone(),
                    "/qn".to_string(),
                    "/norestart".to_string(),
                ],
            )
            .output()
            .map_err(|e| anyhow!("failed to run msiexec: {e}"))?;
            drop(guard);
            if !out.status.success() && out.status.code() != Some(3010) {
                return Err(anyhow!(
                    "Windows Installer uninstall failed with {}. Finish the uninstall from Settings > Apps > Installed apps.",
                    out.status
                ));
            }
            remove_uninstall_key();
            let _ = crate::autostart::uninstall_silent();
            crate::update::discard_pending(profile_path);
            println!("Removed Microphone Utilities through Windows Installer.");
            println!("Your voice profile, settings, feature state, and noise profiles were kept.");
            return Ok(());
        }

        let mode = match mode {
            RemoveMode::Ask if installed => match ask_remove_choice(&install_dir) {
                AskChoice::Remove => RemoveMode::Remove,
                AskChoice::Keep => RemoveMode::Keep,
                AskChoice::Cancel => {
                    println!("Uninstall cancelled. Nothing was changed.");
                    return Ok(());
                }
            },
            // A portable copy has no installation marker: never delete files
            // just because the user ran `--uninstall` from that folder.
            RemoveMode::Ask => RemoveMode::Keep,
            other => other,
        };
        let remove_files = mode == RemoveMode::Remove && installed;

        // Ask a running live processor to stop (IPC quit plus the local
        // stop-request file), then wait for the single-instance mutex so its
        // exit save can finish before files are removed.
        let _ = crate::ipc::stop_processor(profile_path, std::time::Duration::from_secs(8));
        let mut guard = None;
        for _ in 0..50 {
            if let Ok(Some(g)) = crate::instance::acquire(crate::instance::INSTANCE_MUTEX_NAME) {
                guard = Some(g);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if guard.is_none() {
            return Err(anyhow!(
                "Microphone Utilities is still running; uninstall was aborted. Close the app window and tray icon, stop the processor, and try again."
            ));
        }

        // Auto-start Run entry + hidden VBS (idempotent), Apps & Features key,
        // Start Menu/Desktop shortcuts, and any staged update files.
        let _ = crate::autostart::uninstall_silent();
        remove_uninstall_key();
        remove_shortcuts(&exe);
        crate::update::discard_pending(profile_path);

        if remove_files {
            let temp = std::env::temp_dir();
            std::fs::create_dir_all(&temp)?;
            let script_path = cleanup_script_path(&temp, std::process::id());
            let script = cleanup_script(&install_dir, std::process::id(), &script_path);
            std::fs::write(&script_path, script)
                .map_err(|e| anyhow!("failed to write cleanup script {}: {e}", script_path.display()))?;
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
            let mut cmd = hidden_command("powershell", &args);
            cmd.current_dir(&temp);
            cmd.spawn()
                .map_err(|e| anyhow!("failed to start uninstall cleanup: {e}"))?;
            println!(
                "Removed Microphone Utilities. The install folder will be deleted after this window closes: {}",
                install_dir.display()
            );
        } else if installed {
            println!("Removed Microphone Utilities shortcuts, startup entry, and Windows registration.");
            println!(
                "Program files were kept in {}. Delete that folder manually if you no longer want the files.",
                install_dir.display()
            );
        } else {
            println!(
                "Removed shortcuts and registry entries. Left program files in {} because it does not look like an installed copy (portable build).",
                install_dir.display()
            );
        }
        println!("Your voice profile, settings, feature state, and noise profiles were kept.");
        Ok(())
    }
}

/// Path of the generated cleanup script for a given temp directory and PID.
#[cfg(any(windows, test))]
pub fn cleanup_script_path(temp_dir: &Path, pid: u32) -> std::path::PathBuf {
    temp_dir.join(format!("microphone-utilities-uninstall-{}.ps1", pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_installed_directories_by_marker() {
        let dir = std::env::temp_dir().join(format!("mu_uninstall_marker_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_installed_dir(&dir));
        // An unrelated uninstall.cmd in a portable folder is not an install marker.
        std::fs::write(dir.join("uninstall.cmd"), b"@echo off").unwrap();
        assert!(!is_installed_dir(&dir));
        std::fs::write(dir.join(INSTALL_MARKER), b"9.9.9\n").unwrap();
        assert!(is_installed_dir(&dir));
        let _ = std::fs::remove_dir_all(&dir);

        let dir2 = std::env::temp_dir().join(format!("mu_uninstall_marker2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir2);
        std::fs::create_dir_all(&dir2).unwrap();
        std::fs::write(dir2.join(".mu-install"), b"0.7.0").unwrap();
        assert!(is_installed_dir(&dir2));
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn cleanup_script_waits_removes_and_escapes_quotes() {
        let script_path = Path::new(r"C:\Temp\mu-uninstall.ps1");
        let script = cleanup_script(Path::new(r"C:\Users\O'Brien\AppData\Local\Programs\Microphone Utilities"), 4242, script_path);
        assert!(script.contains("$waitPid = 4242"));
        assert!(script.contains("O''Brien"));
        assert!(script.contains("Remove-Item -LiteralPath $dir -Recurse -Force"));
        assert!(script.contains("Win32_Process"));
        assert!(script.contains("Stop-Process"));
        assert!(script.contains(r"'C:\Temp\mu-uninstall.ps1'"));
        assert!(script.contains("for ($i = 0; $i -lt 900; $i++)"));
        assert!(script.contains("for ($i = 0; $i -lt 240; $i++)"));
        assert!(script.contains("$marker = "));
        assert!(script.contains("Join-Path $dir '.mu-install'"));
        assert!(UNINSTALL_KEY.ends_with(r"Uninstall\Microphone Utilities"));
        assert_eq!(
            cleanup_script_path(Path::new(r"C:\Temp"), 99),
            Path::new(r"C:\Temp").join("microphone-utilities-uninstall-99.ps1")
        );
    }
}
