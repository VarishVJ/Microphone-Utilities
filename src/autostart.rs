//! Windows per-user auto-start (HKCU Run) and detached `--daemon` launch helpers.

use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};

pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_VALUE: &str = "Microphone Utilities";
const HIDDEN_LAUNCHER_FILE: &str = "autostart-hidden.vbs";
/// Remembers the chosen logon mode so a deleted or damaged VBS wrapper is
/// recreated with the same mode instead of silently downgrading Tray to Core.
const MODE_MARKER_FILE: &str = "autostart-mode.txt";

/// What the per-user logon entry starts. Both modes stay in the background and
/// never open the app window; `Tray` also shows the lightweight tray helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupMode {
    /// Headless audio processor only (no window, no tray icon).
    Core,
    /// Lightweight tray helper; it starts the audio processor and shows a tray icon.
    Tray,
}

impl StartupMode {
    pub fn id(self) -> &'static str {
        match self {
            StartupMode::Core => "core",
            StartupMode::Tray => "core-tray",
        }
    }

    #[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
    pub fn from_id(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => None,
            "core" | "core-only" | "background" => Some(StartupMode::Core),
            "core-tray" | "tray" => Some(StartupMode::Tray),
            _ => None,
        }
    }
}

/// Pick the startup mode from a generated launcher command or Run value.
pub fn mode_from_command(command: &str) -> StartupMode {
    if command.to_ascii_lowercase().contains("--tray-helper") {
        StartupMode::Tray
    } else {
        StartupMode::Core
    }
}

fn config_dir_path() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("dev", "Microphone Utilities", "Microphone Utilities")
        .ok_or_else(|| anyhow!("could not resolve config directory for hidden launcher"))?;
    Ok(dirs.config_dir().to_path_buf())
}

/// Path of the generated VBS wrapper that launches the daemon with a hidden
/// window. Kept in the user's config directory (independent of `--profile`).
pub fn hidden_launcher_path() -> Result<PathBuf> {
    Ok(config_dir_path()?.join(HIDDEN_LAUNCHER_FILE))
}

fn mode_marker_path() -> Result<PathBuf> {
    Ok(config_dir_path()?.join(MODE_MARKER_FILE))
}

fn marker_mode() -> Option<StartupMode> {
    let path = mode_marker_path().ok()?;
    let text = std::fs::read_to_string(path).ok()?;
    StartupMode::from_id(&text)
}

/// VBScript that runs `command` with window style 0 (hidden) and returns
/// immediately. Double quotes inside the command are VBScript-escaped.
pub fn vbs_script(command: &str) -> String {
    // VBScript string literals cannot span lines; flatten any control line
    // breaks from unusual command-line arguments so the wrapper stays valid.
    let flattened = command
        .replace("\r\n", " ")
        .replace(['\r', '\n'], " ");
    let escaped = flattened.replace('"', "\"\"");
    format!(
        "Option Explicit\r\nDim shell\r\nSet shell = CreateObject(\"WScript.Shell\")\r\nshell.Run \"{}\", 0, False\r\n",
        escaped
    )
}

/// Extract the target executable from the generated launcher script's
/// `shell.Run` command. Returns `None` if the script does not look like our
/// wrapper or the command has no parseable executable path.
fn vbs_script_target(existing: &str) -> Option<String> {
    if !(existing.contains("WScript.Shell") && existing.contains("shell.Run")) {
        return None;
    }
    let marker = "shell.Run \"";
    let start = existing.find(marker)? + marker.len();
    // Decode the VBScript string literal (`""` -> `"`) up to its closing quote.
    let mut cmd = String::new();
    let mut chars = existing[start..].chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if chars.peek() == Some(&'"') {
                chars.next();
                cmd.push('"');
                continue;
            }
            break;
        }
        cmd.push(c);
    }
    let cmd = cmd.trim_start();
    if cmd.is_empty() {
        return None;
    }
    if let Some(rest) = cmd.strip_prefix('"') {
        // Unquote the Windows command-line quoted executable path.
        let mut out = String::new();
        let mut backslashes = 0usize;
        for c in rest.chars() {
            match c {
                '\\' => backslashes += 1,
                '"' => {
                    if backslashes % 2 == 1 {
                        out.push_str(&"\\".repeat(backslashes / 2));
                        out.push('"');
                        backslashes = 0;
                    } else {
                        out.push_str(&"\\".repeat(backslashes / 2));
                        return Some(out);
                    }
                }
                _ => {
                    out.push_str(&"\\".repeat(backslashes));
                    out.push(c);
                    backslashes = 0;
                }
            }
        }
        None
    } else {
        Some(cmd.split_whitespace().next()?.to_string())
    }
}

/// Decide whether an existing hidden launcher script needs to be regenerated.
/// If it is already the expected script, or still points at the current
/// executable (with possibly different saved flags), leave it untouched so a
/// manual foreground run with one-off flags does not rewrite the logon command.
/// A script pointing at a different executable that still exists is also left
/// alone so a one-off run of a downloaded/temp copy cannot hijack auto-start.
/// Missing/empty scripts or scripts whose target executable no longer exists
/// are refreshed.
fn vbs_script_needs_heal(existing: &str, current_exe: &str, expected: &str) -> bool {
    if existing == expected {
        return false;
    }
    if existing.trim().is_empty() {
        return true;
    }
    let Some(target) = vbs_script_target(existing) else {
        return true;
    };
    if !current_exe.is_empty()
        && (target.eq_ignore_ascii_case(current_exe)
            || (!cfg!(windows) && target == current_exe))
    {
        return false;
    }
    !Path::new(&target).exists()
}

/// Options that consume the following command-line argument as their value.
/// Used by launch-flag stripping so an option value that happens to look like
/// `--daemon` or `--log-file` is preserved instead of dropped.
const VALUE_OPTIONS: &[&str] = &[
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
    "--profile",
    "--update-mode",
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

/// Remove launch-control flags from an argument list without touching option
/// values (e.g. a path literally named `--daemon` passed to `--profile`).
fn strip_launch_args(args: &[String], strip_autostart_flags: bool, strip_log_file: bool) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0usize;
    let mut expect_value = false;
    while i < args.len() {
        let a = &args[i];
        if expect_value {
            out.push(a.clone());
            expect_value = false;
            i += 1;
            continue;
        }
        if strip_log_file && a == "--log-file" {
            // Skip the flag and its value (even if the value starts with `--`).
            i += 2;
            continue;
        }
        if strip_log_file && a.starts_with("--log-file=") {
            i += 1;
            continue;
        }
        if a == "--daemon" {
            i += 1;
            continue;
        }
        if strip_autostart_flags
            && matches!(
                a.as_str(),
                "--install-autostart"
                    | "--uninstall-autostart"
                    | "--autostarted"
                    | "--autostart-tray"
                    | "--tray-helper"
            )
        {
            i += 1;
            continue;
        }
        // A GUI launched by the tray helper uses `<exe> --profile P ui`.
        // Never copy that `ui`/`run` subcommand into the logon command: with
        // `--daemon` present, `ui` would open the app window at logon instead
        // of starting the headless processor. Bare tokens only: option values
        // are already consumed by `expect_value` above.
        if strip_autostart_flags && matches!(a.as_str(), "ui" | "run") {
            i += 1;
            continue;
        }
        out.push(a.clone());
        if VALUE_OPTIONS.contains(&a.as_str()) {
            expect_value = true;
        }
        i += 1;
    }
    out
}

/// Executable plus forwarded arguments (excluding launch-control flags) used
/// for the auto-start entry and display.
fn launch_parts(mode: StartupMode) -> Result<(PathBuf, String)> {
    let exe = std::env::current_exe().context("failed to locate current executable")?;
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut args: Vec<String> = strip_launch_args(&raw, true, false)
        .iter()
        .map(|a| quote_arg(a))
        .collect();
    // Logon starts never open a console window or the app window. `--autostarted`
    // lets the launched process mark the auto-start feature as used.
    match mode {
        StartupMode::Core => args.push("--daemon".to_string()),
        StartupMode::Tray => args.push("--tray-helper".to_string()),
    }
    args.push("--autostarted".to_string());
    Ok((exe, args.join(" ")))
}

/// Build the command line used by the auto-start entry for `mode`.
pub fn launch_command_for(mode: StartupMode) -> Result<String> {
    let (exe, args) = launch_parts(mode)?;
    if args.is_empty() {
        Ok(quote_arg(&exe.to_string_lossy()))
    } else {
        Ok(format!("{} {}", quote_arg(&exe.to_string_lossy()), args))
    }
}

pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c.is_whitespace() || c == '"') {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for c in arg.chars() {
        if c == '\\' {
            backslashes += 1;
        } else if c == '"' {
            out.push_str(&"\\".repeat(backslashes * 2 + 1));
            out.push('"');
            backslashes = 0;
        } else {
            out.push_str(&"\\".repeat(backslashes));
            out.push(c);
            backslashes = 0;
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// If `--daemon` was passed, spawn a detached background copy and return `Ok(true)`
/// so the foreground process exits immediately. Returns `Ok(false)` when the
/// current process should continue running normally.
pub fn detach(log_file: Option<&Path>) -> Result<bool> {
    #[cfg(windows)]
    {
        let pid = win_detach::spawn_detached(log_file)?;
        match log_file {
            Some(p) => println!(
                "Started Microphone Utilities in the background (PID {}). Logs: {}",
                pid,
                p.display()
            ),
            None => println!("Started Microphone Utilities in the background (PID {}).", pid),
        }
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        use std::fs::OpenOptions;
        use std::process::{Command, Stdio};
        let exe = std::env::current_exe().context("failed to locate current executable")?;
        let raw: Vec<String> = std::env::args().skip(1).collect();
        let args = strip_launch_args(&raw, false, true);
        let mut cmd = Command::new(&exe);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(p) = log_file {
            if let Some(parent) = p.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
            if let Ok(file) = OpenOptions::new().create(true).append(true).open(p) {
                let err = file.try_clone().ok();
                cmd.stdout(Stdio::from(file));
                if let Some(err) = err {
                    cmd.stderr(Stdio::from(err));
                }
            }
        }
        // Start a new process group so a closed terminal cannot hang up the
        // background processor (the Unix counterpart of DETACHED_PROCESS).
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let child = cmd
            .spawn()
            .map_err(|e| anyhow!("failed to start the background processor: {e}"))?;
        match log_file {
            Some(p) => println!(
                "Started Microphone Utilities in the background (PID {}). Logs: {}",
                child.id(),
                p.display()
            ),
            None => println!(
                "Started Microphone Utilities in the background (PID {}).",
                child.id()
            ),
        }
        Ok(true)
    }
}

/// `std::process::Command` inherits every inheritable handle of the parent when
/// redirecting stdio, which keeps a caller's stdout pipe open until the daemon
/// exits (`& microphone-utilities --daemon` would hang in a shell). Launch via
/// `CreateProcessW` with `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` so only our NUL
/// stdio handle is inherited.
#[cfg(windows)]
mod win_detach {
    use super::quote_arg;
    use anyhow::{anyhow, Result};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_APPEND_DATA, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_ALWAYS, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
        UpdateProcThreadAttribute, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS,
        EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    };

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    struct AttrListGuard(LPPROC_THREAD_ATTRIBUTE_LIST);
    impl Drop for AttrListGuard {
        fn drop(&mut self) {
            unsafe {
                DeleteProcThreadAttributeList(self.0);
            }
        }
    }

    pub fn spawn_detached(log_file: Option<&Path>) -> Result<u32> {
        let exe = std::env::current_exe()?;
        // Strip launch-control flags that are consumed here so the child does
        // not re-detach or warn about --log-file. Option-aware so values that
        // happen to look like flags (e.g. `--profile --daemon`) survive.
        let raw: Vec<String> = std::env::args().skip(1).collect();
        let args: Vec<String> = super::strip_launch_args(&raw, false, true)
            .iter()
            .map(|a| quote_arg(a))
            .collect();
        let mut cmdline = quote_arg(&exe.to_string_lossy());
        for a in &args {
            cmdline.push(' ');
            cmdline.push_str(a);
        }

        // Prepare/rotate the optional log file before opening it for append.
        let mut log_w: Option<Vec<u16>> = None;
        if let Some(p) = log_file {
            if let Some(parent) = p.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        anyhow!("failed to create log directory {}: {}", parent.display(), e)
                    })?;
                }
            }
            const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
            if std::fs::metadata(p).map(|m| m.len() > MAX_LOG_BYTES).unwrap_or(false) {
                // Append `.old` to the full file name (`daemon.log` → `daemon.log.old`).
                let mut old_name = p.as_os_str().to_os_string();
                old_name.push(".old");
                let old = PathBuf::from(old_name);
                let _ = std::fs::remove_file(&old);
                let _ = std::fs::rename(p, old);
            }
            log_w = Some(wide(p.as_os_str()));
        }

        let mut cmd_w = wide(OsStr::new(&cmdline));
        let exe_w = wide(exe.as_os_str());
        let nul_w = wide(OsStr::new("NUL"));

        unsafe {
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: ptr::null_mut(),
                bInheritHandle: 1,
            };
            let h_nul = CreateFileW(
                nul_w.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                &sa,
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            );
            if h_nul == INVALID_HANDLE_VALUE {
                return Err(anyhow!("CreateFileW(NUL) failed: {}", std::io::Error::last_os_error()));
            }
            let _nul_guard = HandleGuard(h_nul);

            let log_guard = if let Some(path) = log_file {
                let w = log_w.as_ref().expect("log path widened above");
                let h = CreateFileW(
                    w.as_ptr(),
                    FILE_APPEND_DATA,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    &sa,
                    OPEN_ALWAYS,
                    FILE_ATTRIBUTE_NORMAL,
                    ptr::null_mut(),
                );
                if h == INVALID_HANDLE_VALUE {
                    return Err(anyhow!(
                        "failed to open log file {}: {}",
                        path.display(),
                        std::io::Error::last_os_error()
                    ));
                }
                Some(HandleGuard(h))
            } else {
                None
            };
            let out_handle = log_guard.as_ref().map(|g| g.0).unwrap_or(h_nul);

            let mut attr_size = 0usize;
            InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut attr_size);
            let words = (attr_size + std::mem::size_of::<usize>() - 1) / std::mem::size_of::<usize>();
            let mut attr_buf: Vec<usize> = vec![0; words.max(1)];
            let attr_list = attr_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            if InitializeProcThreadAttributeList(attr_list, 1, 0, &mut attr_size) == 0 {
                return Err(anyhow!(
                    "InitializeProcThreadAttributeList failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let _attr_guard = AttrListGuard(attr_list);

            let mut handles: [HANDLE; 2] = [h_nul, h_nul];
            let handle_count = if let Some(g) = &log_guard {
                handles[1] = g.0;
                2
            } else {
                1
            };
            if UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_mut_ptr() as *const _,
                handle_count * std::mem::size_of::<HANDLE>(),
                ptr::null_mut(),
                ptr::null_mut(),
            ) == 0
            {
                return Err(anyhow!(
                    "UpdateProcThreadAttribute failed: {}",
                    std::io::Error::last_os_error()
                ));
            }

            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.StartupInfo.hStdInput = h_nul;
            si.StartupInfo.hStdOutput = out_handle;
            si.StartupInfo.hStdError = out_handle;
            si.lpAttributeList = attr_list;

            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                exe_w.as_ptr(),
                cmd_w.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
                ptr::null(),
                ptr::null(),
                &si.StartupInfo,
                &mut pi,
            );
            if ok == 0 {
                return Err(anyhow!("CreateProcessW failed: {}", std::io::Error::last_os_error()));
            }
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            Ok(pi.dwProcessId)
        }
    }
}

/// Install a per-user auto-start entry under HKCU Run. This needs no admin
/// rights (unlike Task Scheduler in the root folder) and supports long paths.
/// The Run value launches a generated hidden VBScript wrapper via `wscript.exe`
/// so no console window flashes at logon.
fn write_hidden_launcher(direct_cmd: &str) -> Result<PathBuf> {
    let path = hidden_launcher_path()?;
    crate::config::write_atomic(&path, &vbs_script(direct_cmd))?;
    Ok(path)
}

#[cfg(windows)]
mod registry {
    use anyhow::{anyhow, Result};
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
        RRF_RT_REG_SZ,
    };

    use super::{RUN_KEY, RUN_VALUE};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn run_subkey() -> Vec<u16> {
        wide(RUN_KEY.strip_prefix("HKCU\\").unwrap_or(RUN_KEY))
    }

    /// Read the HKCU Run value directly through the registry API (no `reg.exe`
    /// child process, so the GUI never flashes a console window or blocks the
    /// UI thread on process creation).
    pub fn read_run_value() -> Result<Option<String>> {
        let subkey = run_subkey();
        let name = wide(RUN_VALUE);
        let mut value_type = 0u32;
        let mut bytes = 0u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                &mut value_type,
                std::ptr::null_mut(),
                &mut bytes,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status != ERROR_SUCCESS {
            return Err(anyhow!("RegGetValueW failed (error {status})"));
        }
        let mut buffer = vec![0u16; (bytes as usize / 2).max(1)];
        let mut buffer_bytes = (buffer.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                &mut value_type,
                buffer.as_mut_ptr().cast(),
                &mut buffer_bytes,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status != ERROR_SUCCESS {
            return Err(anyhow!("RegGetValueW failed (error {status})"));
        }
        let len = (buffer_bytes as usize / 2).min(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..len]);
        Ok(Some(text.trim_end_matches('\0').to_string()))
    }

    pub fn write_run_value(command: &str) -> Result<()> {
        let subkey = run_subkey();
        let name = wide(RUN_VALUE);
        let mut key: HKEY = std::ptr::null_mut();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE | KEY_QUERY_VALUE,
                std::ptr::null(),
                &mut key,
                std::ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(anyhow!("RegCreateKeyExW failed (error {status})"));
        }
        let data = wide(command);
        let status = unsafe {
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast::<u8>(),
                (data.len() * 2) as u32,
            )
        };
        unsafe {
            RegCloseKey(key);
        }
        if status != ERROR_SUCCESS {
            return Err(anyhow!("RegSetValueExW failed (error {status})"));
        }
        Ok(())
    }

    /// Delete the Run value. Returns `true` when a value was removed, `false`
    /// when the key or value was already absent.
    pub fn delete_run_value() -> Result<bool> {
        let subkey = run_subkey();
        let name = wide(RUN_VALUE);
        let mut key: HKEY = std::ptr::null_mut();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut key,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(anyhow!("RegOpenKeyExW failed (error {status})"));
        }
        let status = unsafe { RegDeleteValueW(key, name.as_ptr()) };
        unsafe {
            RegCloseKey(key);
        }
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(anyhow!("RegDeleteValueW failed (error {status})"));
        }
        Ok(true)
    }
}

#[cfg(windows)]
fn set_run_value(cmd: &str) -> Result<()> {
    registry::write_run_value(cmd)
}

/// Current auto-start mode from HKCU Run plus the hidden launcher script, or
/// `None` when no per-user entry exists.
#[cfg(windows)]
pub fn current_mode() -> Option<StartupMode> {
    let value = registry::read_run_value().ok().flatten()?;
    let lower = value.to_lowercase();
    if lower.contains("--tray-helper") {
        return Some(StartupMode::Tray);
    }
    if lower.contains("--daemon") {
        return Some(StartupMode::Core);
    }
    // The Run value normally starts the hidden VBS wrapper, so inspect its command.
    let script = hidden_launcher_path()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let lower_script = script.to_ascii_lowercase();
    if lower_script.contains("--tray-helper") {
        Some(StartupMode::Tray)
    } else if lower_script.contains("--daemon") {
        Some(StartupMode::Core)
    } else {
        // Script missing or corrupt: recover the saved mode, or nothing when
        // this is a fresh entry that never had a marker.
        marker_mode()
    }
}

#[cfg(not(windows))]
pub fn current_mode() -> Option<StartupMode> {
    None
}

/// Self-heal the hidden launcher/registry entry when the executable has moved
/// or the generated VBS was deleted/corrupted. Only acts when an auto-start
/// entry already exists; never creates one for users who did not opt in.
/// Returns `true` when anything was repaired.

pub fn heal_if_installed() -> Result<bool> {
    #[cfg(windows)]
    {
        let current_value = match registry::read_run_value()? {
            Some(value) => value,
            None => return Ok(false),
        };
        let current_exe = std::env::current_exe()
            .context("failed to locate current executable for auto-start self-heal")?
            .to_string_lossy()
            .into_owned();
        let mode = current_mode()
            .or_else(marker_mode)
            .unwrap_or(StartupMode::Core);
        let direct_cmd = launch_command_for(mode)?;
        let expected = vbs_script(&direct_cmd);
        let path = hidden_launcher_path()?;
        let existing = std::fs::read_to_string(&path).unwrap_or_default();
        let script_stale = vbs_script_needs_heal(&existing, &current_exe, &expected);
        let run_wants_script = format!("wscript.exe //B //Nologo {}", quote_arg(&path.to_string_lossy()));
        let registry_ok = current_value
            .trim()
            .eq_ignore_ascii_case(run_wants_script.trim());
        let mut repaired = false;
        if script_stale {
            let _ = write_hidden_launcher(&direct_cmd)?;
            repaired = true;
        }
        if !registry_ok {
            set_run_value(&run_wants_script)?;
            repaired = true;
        }
        Ok(repaired)
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

pub fn install_mode(mode: StartupMode) -> Result<()> {
    #[cfg(windows)]
    {
        let direct_cmd = launch_command_for(mode)?;
        let (cmd, hidden_script) = match write_hidden_launcher(&direct_cmd) {
            Ok(path) => {
                let run = format!("wscript.exe //B //Nologo {}", quote_arg(&path.to_string_lossy()));
                (run, Some(path))
            }
            Err(e) => {
                eprintln!(
                    "[Microphone Utilities] hidden auto-start launcher unavailable ({:#}); falling back to a direct logon command",
                    e
                );
                (direct_cmd.clone(), None)
            }
        };
        set_run_value(&cmd)?;
        if let Ok(path) = mode_marker_path() {
            let _ = crate::config::write_atomic(&path, mode.id());
        }
        println!("Installed per-user logon auto-start entry '{}' ({})", RUN_VALUE, mode.id());
        println!("  {}", cmd);
        if let Some(path) = hidden_script {
            println!("  hidden launcher script: {}", path.display());
        }
        println!("  launch command: {}", direct_cmd);
        match mode {
            StartupMode::Core => println!("It starts the audio processor in the background at next logon, with no app window and no tray icon."),
            StartupMode::Tray => println!("It starts the audio processor with the lightweight tray helper at next logon, with no app window."),
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (mode, RUN_KEY, RUN_VALUE);
        Err(anyhow!("--install-autostart is Windows-only (uses HKCU Run)"))
    }
}

pub fn uninstall() -> Result<()> {
    uninstall_impl(true)
}

/// Like `uninstall`, but silent when no entry exists (used by feature
/// uninstall side effects so routine installs stay quiet).
pub fn uninstall_silent() -> Result<()> {
    uninstall_impl(false)
}

fn uninstall_impl(verbose: bool) -> Result<()> {
    #[cfg(windows)]
    {
        let had_registry_entry = registry::delete_run_value()?;
        let mut removed_script = false;
        if let Ok(path) = hidden_launcher_path() {
            if std::fs::remove_file(&path).is_ok() {
                removed_script = true;
            }
        }
        if let Ok(path) = mode_marker_path() {
            let _ = std::fs::remove_file(path);
        }
        if verbose {
            if !had_registry_entry {
                println!("No auto-start entry '{}' found (nothing to remove).", RUN_VALUE);
            } else {
                println!("Removed auto-start entry '{}'.", RUN_VALUE);
            }
            if removed_script {
                if let Ok(path) = hidden_launcher_path() {
                    println!("Removed hidden launcher script {}.", path.display());
                }
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = verbose;
        Err(anyhow!("--uninstall-autostart is Windows-only (uses HKCU Run)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_arguments_safely() {
        assert_eq!(quote_arg("simple"), "simple");
        assert_eq!(quote_arg("CABLE Input"), "\"CABLE Input\"");
        assert_eq!(quote_arg("say \"hi\""), "\"say \\\"hi\\\"\"");
        // A trailing backslash without whitespace needs no quoting.
        assert_eq!(quote_arg("trailing\\"), "trailing\\");
        assert_eq!(quote_arg("C:\\Program Files\\"), "\"C:\\Program Files\\\\\"");
    }

    #[test]
    fn hidden_launcher_script_escapes_embedded_quotes() {
        let script = vbs_script("\"C:\\Program Files\\MU\\mu.exe\" --daemon --autostarted");
        assert!(script.contains("shell.Run \"\"\"C:\\Program Files\\MU\\mu.exe\"\" --daemon --autostarted\", 0, False"));
        assert!(script.contains("CreateObject(\"WScript.Shell\")"));
        let p = hidden_launcher_path().unwrap();
        assert!(p.to_string_lossy().ends_with("autostart-hidden.vbs"));
    }

    #[test]
    fn hidden_launcher_self_heal_detects_moved_executable_or_missing_script() {
        let exe = r"C:\New Location\mu.exe";
        let expected = vbs_script(&format!("\"{}\" --daemon --autostarted", exe));
        // Exact script or same executable with other flags is left alone.
        assert!(!vbs_script_needs_heal(&expected, exe, &expected));
        let other_flags = vbs_script(&format!("\"{}\" --stats --daemon --autostarted", exe));
        assert!(!vbs_script_needs_heal(&other_flags, exe, &expected));
        // Missing/empty or moved executable is stale and should be regenerated.
        assert!(vbs_script_needs_heal("", exe, &expected));
        let old = vbs_script(r#""C:\Old\mu.exe" --daemon --autostarted"#);
        assert!(vbs_script_needs_heal(&old, exe, &expected));
        assert!(vbs_script_needs_heal("garbage", exe, &expected));

        // A script pointing at another executable that still exists is left
        // alone so a one-off run from a downloaded/temp copy cannot hijack the
        // installed auto-start entry; once that target disappears it heals.
        let dir = std::env::temp_dir().join(format!("mu_autostart_heal_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let other_exe = dir.join("other mu.exe");
        let other = other_exe.to_string_lossy().into_owned();
        std::fs::write(&other_exe, b"stub").unwrap();
        let other_script = vbs_script(&format!("\"{}\" --daemon --autostarted", other));
        assert!(!vbs_script_needs_heal(&other_script, exe, &expected));
        std::fs::remove_file(&other_exe).unwrap();
        assert!(vbs_script_needs_heal(&other_script, exe, &expected));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launch_arg_stripping_is_option_aware() {
        let args: Vec<String> = [
            "--profile",
            "--daemon",
            "--input",
            "Steam Streaming Microphone",
            "--daemon",
            "--log-file",
            "C:\\Temp\\mu.log",
            "--log-file=other.log",
            "--autostarted",
            "--tray-helper",
            "--stats",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        // Detach strips only --daemon and --log-file forms; `--daemon` consumed
        // as the value of `--profile` is preserved.
        let detached = strip_launch_args(&args, false, true);
        assert_eq!(
            detached,
            vec![
                "--profile",
                "--daemon",
                "--input",
                "Steam Streaming Microphone",
                "--autostarted",
                "--tray-helper",
                "--stats"
            ]
        );
        // Auto-start also strips the autostart control flags and appends its own.
        let logon = strip_launch_args(&args, true, false);
        assert_eq!(
            logon,
            vec![
                "--profile",
                "--daemon",
                "--input",
                "Steam Streaming Microphone",
                "--log-file",
                "C:\\Temp\\mu.log",
                "--log-file=other.log",
                "--stats"
            ]
        );
    }

    #[test]
    fn launch_args_drop_ui_subcommand_but_keep_option_values() {
        let args: Vec<String> = ["--profile", "ui", "ui"].iter().map(|s| s.to_string()).collect();
        // `--profile ui` keeps its value; only the bare `ui` subcommand is dropped.
        let logon = strip_launch_args(&args, true, false);
        assert_eq!(logon, vec!["--profile", "ui"]);
        let args: Vec<String> = ["--profile", "C:\\Data\\P", "ui"].iter().map(|s| s.to_string()).collect();
        let logon = strip_launch_args(&args, true, false);
        assert_eq!(logon, vec!["--profile", "C:\\Data\\P"]);
        // The detach path keeps the subcommand so the child runs what was asked.
        let detached = strip_launch_args(&args, false, true);
        assert_eq!(detached, vec!["--profile", "C:\\Data\\P", "ui"]);
    }

    #[test]
    fn vbs_script_flattens_control_breaks_and_escapes_quotes() {
        let script = vbs_script("\"C:\\My App\\mu.exe\" --input \"a\"\r\nb\"");
        assert!(script.contains("shell.Run \""));
        assert!(!script.contains("\r\nb"));
        assert!(script.contains("--input \"\"a\"\" b\"\""));
        // Exactly one shell.Run line plus the expected header lines.
        assert_eq!(script.matches("shell.Run").count(), 1);
        assert_eq!(script.lines().count(), 4);
    }

    #[test]
    fn startup_modes_map_to_commands_and_ids() {
        assert_eq!(StartupMode::from_id("core"), Some(StartupMode::Core));
        assert_eq!(StartupMode::from_id("core-tray"), Some(StartupMode::Tray));
        assert_eq!(StartupMode::from_id("tray"), Some(StartupMode::Tray));
        assert_eq!(StartupMode::from_id("off"), None);
        assert_eq!(StartupMode::Core.id(), "core");
        assert_eq!(StartupMode::Tray.id(), "core-tray");
        assert_eq!(mode_from_command("\"mu.exe\" --tray-helper --autostarted"), StartupMode::Tray);
        assert_eq!(mode_from_command("\"mu.exe\" --daemon --autostarted"), StartupMode::Core);
    }
}
