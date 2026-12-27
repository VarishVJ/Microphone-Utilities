//! Windows per-user auto-start (HKCU Run) and detached `--daemon` launch helpers.

use anyhow::{anyhow, Context, Result};
use std::path::PathBuf;
use std::process::Command;

pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_VALUE: &str = "Microphone Utilities";

/// Executable plus forwarded arguments (excluding launch-control flags) used
/// for the auto-start entry and display.
fn launch_parts() -> Result<(PathBuf, String)> {
    let exe = std::env::current_exe().context("failed to locate current executable")?;
    let mut args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !matches!(a.as_str(), "--daemon" | "--install-autostart" | "--uninstall-autostart"))
        .map(|a| quote_arg(&a))
        .collect();
    // Always detach at logon so auto-start never leaves a console window or a
    // foreground process attached to the user's desktop.
    args.push("--daemon".to_string());
    Ok((exe, args.join(" ")))
}

/// Build the command line used by the auto-start entry.
pub fn launch_command() -> Result<String> {
    let (exe, args) = launch_parts()?;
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
pub fn detach() -> Result<bool> {
    #[cfg(windows)]
    {
        let pid = win_detach::spawn_detached()?;
        println!("Started Microphone Utilities in the background (PID {}).", pid);
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        eprintln!("[Microphone Utilities] --daemon detach is Windows-only; running in foreground.");
        Ok(false)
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
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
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

    pub fn spawn_detached() -> Result<u32> {
        let exe = std::env::current_exe()?;
        let args: Vec<String> = std::env::args()
            .skip(1)
            .filter(|a| a != "--daemon")
            .map(|a| quote_arg(&a))
            .collect();
        let mut cmdline = quote_arg(&exe.to_string_lossy());
        for a in &args {
            cmdline.push(' ');
            cmdline.push_str(a);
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

            let mut handles: [HANDLE; 1] = [h_nul];
            if UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_mut_ptr() as *const _,
                std::mem::size_of_val(&handles),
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
            si.StartupInfo.hStdOutput = h_nul;
            si.StartupInfo.hStdError = h_nul;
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
pub fn install() -> Result<()> {
    #[cfg(windows)]
    {
        let cmd = launch_command()?;
        let output = Command::new("reg")
            .args(["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &cmd, "/f"])
            .output()
            .context("failed to run reg add")?;
        if !output.status.success() {
            let msg = format!(
                "{} {}",
                String::from_utf8_lossy(&output.stdout).trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
            return Err(anyhow!("reg add failed: {}", msg.trim()));
        }
        println!("Installed per-user logon auto-start entry '{}'", RUN_VALUE);
        println!("  {}", cmd);
        println!("It starts automatically at next logon; run `microphone-utilities --daemon` to start now.");
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = RUN_KEY;
        let _ = RUN_VALUE;
        Err(anyhow!("--install-autostart is Windows-only (uses HKCU Run)"))
    }
}

pub fn uninstall() -> Result<()> {
    #[cfg(windows)]
    {
        let query = Command::new("reg")
            .args(["query", RUN_KEY, "/v", RUN_VALUE])
            .output()
            .context("failed to run reg query")?;
        if !query.status.success() {
            println!("No auto-start entry '{}' found (nothing to remove).", RUN_VALUE);
            return Ok(());
        }
        let output = Command::new("reg")
            .args(["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])
            .output()
            .context("failed to run reg delete")?;
        if !output.status.success() {
            let msg = format!(
                "{} {}",
                String::from_utf8_lossy(&output.stdout).trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
            return Err(anyhow!("reg delete failed: {}", msg.trim()));
        }
        println!("Removed auto-start entry '{}'.", RUN_VALUE);
        Ok(())
    }
    #[cfg(not(windows))]
    {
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
}
