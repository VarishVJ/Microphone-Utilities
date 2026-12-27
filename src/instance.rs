//! Single-instance guard so two live processors cannot compete for the same
//! capture/output devices (and the fixed IPC port).
//!
//! On Windows this uses a session-local named mutex: the kernel releases it
//! automatically if the process crashes, so there is no stale lock file to
//! clean up. On other platforms it is a no-op for now.

use anyhow::Result;

pub const INSTANCE_MUTEX_NAME: &str = "Local\\Microphone Utilities live processor";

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

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_is_rejected_until_first_guard_drops() {
        let name = format!("Local\\MicrophoneUtilitiesTest-{}", std::process::id());
        let first = acquire(&name).unwrap().expect("first acquire should succeed");
        assert!(acquire(&name).unwrap().is_none(), "second acquire must be rejected");
        drop(first);
        assert!(acquire(&name).unwrap().is_some(), "mutex should be reusable after drop");
    }
}
