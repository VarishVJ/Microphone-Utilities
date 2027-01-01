//! Single-instance guard so two live processors cannot compete for the same
//! capture/output devices (and the fixed IPC port).
//!
//! On Windows this uses a session-local named mutex: the kernel releases it
//! automatically if the process crashes, so there is no stale lock file to
//! clean up. On other platforms it is a no-op for now.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub const INSTANCE_MUTEX_NAME: &str = "Local\\Microphone Utilities live processor";
pub const FEATURE_STATE_LOCK_NAME: &str = "Local\\Microphone Utilities feature state";

#[cfg(windows)]
pub struct InstanceGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(windows)]
pub fn acquire(name: &str) -> Result<Option<InstanceGuard>> {
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let handle = CreateMutexW(ptr::null(), 0, wide.as_ptr());
        if handle.is_null() {
            return Err(anyhow::anyhow!(
                "CreateMutexW failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(handle);
            Ok(None)
        } else {
            Ok(Some(InstanceGuard { handle }))
        }
    }
}

#[cfg(not(windows))]
pub struct InstanceGuard;

#[cfg(not(windows))]
pub fn acquire(_name: &str) -> Result<Option<InstanceGuard>> {
    Ok(Some(InstanceGuard))
}

/// Non-owning check for an existing named mutex. Unlike `acquire`, this never
/// creates or owns the mutex, so a status poll cannot race a starting processor.
#[cfg(windows)]
#[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
pub fn exists(name: &str) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};

    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let handle = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide.as_ptr());
        if handle.is_null() {
            false
        } else {
            CloseHandle(handle);
            true
        }
    }
}

#[cfg(not(windows))]
#[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
pub fn exists(_name: &str) -> bool {
    false
}

/// Stop-request file beside the profile/settings. A running processor polls
/// this file, so the app, tray, updater, and uninstaller can stop it even when
/// the optional `ipc-control` feature is not installed and no IPC listener is
/// running. This is a local signal only; it cannot change any setting.
pub fn stop_request_path(profile_path: &Path) -> PathBuf {
    profile_path.with_file_name("processor.stop")
}

/// Ask the running processor to stop. The processor exits within its next
/// control-loop tick (about 250 ms) and clears this file on the way out.
pub fn request_stop(profile_path: &Path) -> Result<()> {
    let path = stop_request_path(profile_path);
    let text = format!("pid={}\n", std::process::id());
    std::fs::write(&path, text)
        .with_context(|| format!("failed to write stop request {}", path.display()))
}

pub fn clear_stop_request(profile_path: &Path) {
    let _ = std::fs::remove_file(stop_request_path(profile_path));
}

pub fn stop_requested(profile_path: &Path) -> bool {
    stop_request_path(profile_path).exists()
}

/// Clears a stale stop request when the processor acquires the single-instance
/// guard and removes the request again when the processor exits (normal exit,
/// panic, or early return).
pub struct StopRequestGuard {
    path: PathBuf,
}

impl StopRequestGuard {
    pub fn arm(profile_path: &Path) -> Self {
        let path = stop_request_path(profile_path);
        let _ = std::fs::remove_file(&path);
        Self { path }
    }
}

impl Drop for StopRequestGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Short-lived cross-process lock for read-modify-write updates to shared state
/// files (e.g. `features.toml`). Waits up to `timeout_ms` for a concurrent
/// holder and returns `Ok(None)` on timeout.
#[cfg(windows)]
pub struct NamedLock {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl Drop for NamedLock {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Threading::ReleaseMutex(self.handle);
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(windows)]
pub fn lock_wait(name: &str, timeout_ms: u32) -> Result<Option<NamedLock>> {
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let handle = CreateMutexW(ptr::null(), 0, wide.as_ptr());
        if handle.is_null() {
            return Err(anyhow::anyhow!(
                "CreateMutexW failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let wait = WaitForSingleObject(handle, timeout_ms);
        if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
            Ok(Some(NamedLock { handle }))
        } else {
            CloseHandle(handle);
            if wait == WAIT_TIMEOUT {
                Ok(None)
            } else {
                Err(anyhow::anyhow!(
                    "WaitForSingleObject failed: {}",
                    std::io::Error::last_os_error()
                ))
            }
        }
    }
}

#[cfg(not(windows))]
pub struct NamedLock;

#[cfg(not(windows))]
pub fn lock_wait(_name: &str, _timeout_ms: u32) -> Result<Option<NamedLock>> {
    Ok(Some(NamedLock))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_is_rejected_until_first_guard_drops() {
        let name = format!("Local\\MicrophoneUtilitiesTest-{}", std::process::id());
        assert!(!exists(&name));
        let first = acquire(&name).unwrap().expect("first acquire should succeed");
        assert!(exists(&name));
        assert!(acquire(&name).unwrap().is_none(), "second acquire must be rejected");
        drop(first);
        assert!(!exists(&name));
        assert!(acquire(&name).unwrap().is_some(), "mutex should be reusable after drop");
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn stubs_are_permissive_and_never_report_a_live_instance() {
        // Non-Windows builds do not implement a cross-process single-instance
        // guard; acquire and lock_wait always succeed so callers never block.
        let name = "Local\\MicrophoneUtilitiesTest-stub";
        assert!(!exists(name));
        let first = acquire(name).unwrap();
        let second = acquire(name).unwrap();
        assert!(first.is_some() && second.is_some());
        drop(first);
        assert!(!exists(name));
        let lock = lock_wait(name, 0).unwrap();
        assert!(lock.is_some());
        let _second_lock = lock_wait(name, 0).unwrap();
        assert!(lock.is_some());
    }

    #[test]
    fn stop_request_file_round_trips_and_arm_clears_stale_requests() {
        let dir = std::env::temp_dir().join(format!("mu_stop_request_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let profile = dir.join("profile.toml");
        assert!(!stop_requested(&profile));
        request_stop(&profile).unwrap();
        assert!(stop_requested(&profile));
        assert!(std::fs::read_to_string(stop_request_path(&profile)).unwrap().contains("pid="));
        // A new processor clears a stale request, then removes its own on drop.
        {
            let _guard = StopRequestGuard::arm(&profile);
            assert!(!stop_requested(&profile));
            request_stop(&profile).unwrap();
            assert!(stop_requested(&profile));
        }
        assert!(!stop_requested(&profile));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
