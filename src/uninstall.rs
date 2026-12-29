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

/// Only delete the program folder when it looks like a real installation, so
/// running `--uninstall` from a portable download does not remove unrelated
/// files from that folder.
#[cfg(any(windows, test))]
pub fn is_installed_dir(dir: &Path) -> bool {
    dir.join("uninstall.cmd").is_file() || dir.join(".mu-install").is_file()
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
    s.push_str("Start-Sleep -Milliseconds 250\r\n");
    s.push_str(&format!(
        "$dir = {}\r\n",
        ps_quote(&install_dir.to_string_lossy())
    ));
    s.push_str("for ($i = 0; $i -lt 240; $i++) {\r\n");
    s.push_str("  if (-not (Test-Path -LiteralPath $dir)) { break }\r\n");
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
fn remove_shortcuts() {
    let script = "$ErrorActionPreference='SilentlyContinue'; \
        Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath('Programs')) 'Microphone Utilities.lnk') -Force -ErrorAction SilentlyContinue; \
        Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Microphone Utilities.lnk') -Force -ErrorAction SilentlyContinue";
    let _ = hidden_command(
        "powershell",
        &[
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-Command".to_string(),
            script.to_string(),
        ],
    )
    .output();
}

/// Stop the live processor (via IPC), remove registration/shortcuts/startup
/// entries, and schedule deletion of the installed files after this process
/// exits. Returns the install directory when files are scheduled for removal.
pub fn run(profile_path: &Path) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = profile_path;
        Err(anyhow!("--uninstall is only supported on Windows"))
    }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| anyhow!("failed to locate current executable: {e}"))?;
        let install_dir = exe
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| anyhow!("could not determine the install directory"))?;

        // Ask a running live processor to quit, then wait for the single-instance
        // mutex so its exit save can finish before files are removed.
        let _ = crate::ipc::send_command(
            &["quit".to_string()],
            &crate::config::ipc_token_path(profile_path),
            None,
        );
        let _guard = {
            let mut guard = None;
            for _ in 0..50 {
                if let Ok(Some(g)) = crate::instance::acquire(crate::instance::INSTANCE_MUTEX_NAME) {
                    guard = Some(g);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            guard
        };

        // Auto-start Run entry + hidden VBS (idempotent), Apps & Features key,
        // Start Menu/Desktop shortcuts, and any staged update files.
        let _ = crate::autostart::uninstall_silent();
        remove_uninstall_key();
        remove_shortcuts();
        crate::update::discard_pending(profile_path);

        if is_installed_dir(&install_dir) {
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
        std::fs::write(dir.join("uninstall.cmd"), b"@echo off").unwrap();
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
        assert!(script.contains(r"'C:\Temp\mu-uninstall.ps1'"));
        assert!(script.contains("for ($i = 0; $i -lt 900; $i++)"));
        assert!(script.contains("for ($i = 0; $i -lt 240; $i++)"));
        assert!(UNINSTALL_KEY.ends_with(r"Uninstall\Microphone Utilities"));
        assert_eq!(
            cleanup_script_path(Path::new(r"C:\Temp"), 99),
            Path::new(r"C:\Temp").join("microphone-utilities-uninstall-99.ps1")
        );
    }
}
