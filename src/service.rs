//! Windows Service integration: install/uninstall/status via `sc.exe`, and a
//! minimal ServiceMain dispatcher that runs the processor with `--service-run`.
//! On non-Windows platforms these entry points report a clear error.

use anyhow::{anyhow, Result};
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg_attr(not(windows), allow(dead_code))]
pub const SERVICE_NAME: &str = "MicrophoneUtilities";
#[cfg_attr(not(windows), allow(dead_code))]
pub const SERVICE_DISPLAY_NAME: &str = "Microphone Utilities";
#[cfg_attr(not(windows), allow(dead_code))]
pub const SERVICE_DESCRIPTION: &str =
    "Runs the Microphone Utilities audio processor in the background at system startup.";

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn stop_requested() -> bool {
    STOP_REQUESTED.load(Ordering::SeqCst)
}

#[cfg(windows)]
fn run_sc(args: &[String]) -> Result<std::process::Output> {
    let out = std::process::Command::new("sc.exe")
        .args(args)
        .output()
        .map_err(|e| anyhow!("could not run sc.exe: {}", e))?;
    Ok(out)
}

#[cfg(windows)]
fn sc_text(out: &std::process::Output) -> String {
    let mut s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !err.is_empty() {
        if !s.is_empty() {
            s.push('\n');
        }
        s.push_str(&err);
    }
    s
}

#[cfg(windows)]
fn exe_path() -> Result<String> {
    let exe = std::env::current_exe()?;
    Ok(exe.display().to_string())
}

/// Install the background service. Requires an elevated (Administrator) shell.
pub fn install() -> Result<()> {
    #[cfg(windows)]
    {
        let exe = exe_path()?;
        let bin_path = format!("\"{}\" --service-run", exe);
        let out = run_sc(&[
            "create".into(),
            SERVICE_NAME.into(),
            "binPath=".into(),
            bin_path,
            "start=".into(),
            "auto".into(),
            "DisplayName=".into(),
            SERVICE_DISPLAY_NAME.into(),
        ])?;
        if !out.status.success() {
            let text = sc_text(&out);
            if text.contains("1073") {
                return Err(anyhow!(
                    "the {} service already exists; run `service uninstall` first. ({})",
                    SERVICE_NAME,
                    text.lines().next().unwrap_or("")
                ));
            }
            return Err(anyhow!(
                "sc.exe create failed (run from an Administrator terminal): {}",
                text
            ));
        }
        // Description and failure recovery are best-effort polish.
        let _ = run_sc(&[
            "description".into(),
            SERVICE_NAME.into(),
            SERVICE_DESCRIPTION.into(),
        ]);
        let _ = run_sc(&[
            "failure".into(),
            SERVICE_NAME.into(),
            "reset=".into(),
            "86400".into(),
            "actions=".into(),
            "restart/5000/restart/10000/nothing/0".into(),
        ]);
        println!(
            "Installed service '{}' (runs as LocalSystem in Session 0; set the logon account in services.msc if the processor must see a desktop microphone). Start it with `sc.exe start {}` or restart Windows.",
            SERVICE_NAME, SERVICE_NAME
        );
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(anyhow!("`service install` is only available on Windows"))
    }
}

pub fn uninstall() -> Result<()> {
    #[cfg(windows)]
    {
        let _ = run_sc(&["stop".into(), SERVICE_NAME.into()]);
        let out = run_sc(&["delete".into(), SERVICE_NAME.into()])?;
        if !out.status.success() {
            return Err(anyhow!(
                "sc.exe delete failed (run from an Administrator terminal): {}",
                sc_text(&out)
            ));
        }
        println!("Uninstalled service '{}'.", SERVICE_NAME);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(anyhow!("`service uninstall` is only available on Windows"))
    }
}

pub fn status() -> Result<()> {
    #[cfg(windows)]
    {
        let out = run_sc(&["query".into(), SERVICE_NAME.into()])?;
        let text = sc_text(&out);
        if !out.status.success() {
            if text.contains("1060") {
                println!("Service '{}' is not installed.", SERVICE_NAME);
                return Ok(());
            }
            return Err(anyhow!("sc.exe query failed: {}", text));
        }
        println!("{}", text);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(anyhow!("`service status` is only available on Windows"))
    }
}

/// Entry point for `--service-run`: starts the Windows Service Control Manager
/// dispatcher and blocks until the service is stopped.
pub fn run_service() -> Result<()> {
    #[cfg(windows)]
    {
        win::run_dispatcher()
    }
    #[cfg(not(windows))]
    {
        Err(anyhow!("--service-run is only available on Windows"))
    }
}

/// The body executed inside the service: run the normal processor loop with
/// default configuration until STOP is requested.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn run_service_body() -> Result<()> {
    let cli = <crate::Cli as clap::Parser>::parse_from(["microphone-utilities"]);
    let profile_path = crate::config::resolve_profile_path(cli.profile.clone())?;
    crate::run_processor(cli, profile_path)
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::atomic::AtomicPtr;
    use std::thread;
    use std::time::Duration;
    use windows_sys::core::PWSTR;
    use windows_sys::Win32::Foundation::NO_ERROR;
    use windows_sys::Win32::System::Services::{
        RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        SERVICE_ACCEPT_STOP, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
        SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_HANDLE,
        SERVICE_STOP_PENDING, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    };

    static STATUS_HANDLE: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn report(state: u32, controls: u32, wait_hint: u32) {
        let handle = STATUS_HANDLE.load(Ordering::SeqCst);
        if handle.is_null() {
            return;
        }
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: controls,
            dwWin32ExitCode: 0,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: 0,
            dwWaitHint: wait_hint,
        };
        unsafe {
            SetServiceStatus(handle as SERVICE_STATUS_HANDLE, &status);
        }
    }

    unsafe extern "system" fn ctrl_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut c_void,
        _context: *mut c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                STOP_REQUESTED.store(true, Ordering::SeqCst);
                report(SERVICE_STOP_PENDING, 0, 5000);
            }
            _ => {}
        }
        NO_ERROR
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
        let name_w = wide(SERVICE_NAME);
        let handle = RegisterServiceCtrlHandlerExW(
            name_w.as_ptr(),
            Some(ctrl_handler),
            null_mut(),
        );
        if handle.is_null() {
            return;
        }
        STATUS_HANDLE.store(handle as *mut c_void, Ordering::SeqCst);
        report(SERVICE_START_PENDING, 0, 5000);
        report(SERVICE_RUNNING, SERVICE_ACCEPT_STOP, 0);

        let worker = thread::Builder::new()
            .name("mu-service-worker".into())
            .spawn(|| {
                if let Err(e) = super::run_service_body() {
                    eprintln!("[Microphone Utilities] service worker stopped: {:#}", e);
                }
            });
        match worker {
            Ok(worker) => {
                // Wait for a stop request or an unexpected worker exit.
                loop {
                    if STOP_REQUESTED.load(Ordering::SeqCst) || worker.is_finished() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(200));
                }
                if !worker.is_finished() {
                    // Give the processor loop a moment to notice the stop flag
                    // (the shared-state watcher polls every 200 ms).
                    STOP_REQUESTED.store(true, Ordering::SeqCst);
                }
                let _ = worker.join();
            }
            Err(e) => {
                eprintln!("[Microphone Utilities] could not start service worker: {}", e);
            }
        }
        report(SERVICE_STOPPED, 0, 0);
    }

    pub fn run_dispatcher() -> Result<()> {
        STOP_REQUESTED.store(false, Ordering::SeqCst);
        let name_w = wide(SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: name_w.as_ptr() as PWSTR,
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: null_mut(),
                lpServiceProc: None,
            },
        ];
        let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
        if ok == 0 {
            return Err(anyhow!(
                "StartServiceCtrlDispatcherW failed ({}); --service-run must be started by the Windows Service Control Manager",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_flag_toggles() {
        STOP_REQUESTED.store(true, Ordering::SeqCst);
        assert!(stop_requested());
        STOP_REQUESTED.store(false, Ordering::SeqCst);
        assert!(!stop_requested());
    }

    #[cfg(not(windows))]
    #[test]
    fn service_actions_report_platform_error() {
        assert!(install().is_err());
        assert!(uninstall().is_err());
        assert!(status().is_err());
        assert!(run_service().is_err());
    }
}
