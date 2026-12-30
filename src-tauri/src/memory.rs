//! Strict <= 385 MB RAM budget helpers: Win32 working-set trimming, live process
//! memory reporting, WebView2 low-memory browser flags, dedicated WebView2 data dir,
//! UAC elevation check, and single-instance mutex guard.

use std::path::PathBuf;

/// Hard maximum total RAM budget ceiling in MB (shared with the UI meter).
pub const MAX_MEMORY_BUDGET_MB: u32 = 385;

/// Chromium / WebView2 browser flags enforcing a tight JS heap ceiling and disabling
/// unused background subsystems so peak UI-open RAM stays well under 150-180 MB.
pub const WEBVIEW2_BROWSER_ARGS: &str = "--js-flags=--max-old-space-size=96 --disable-gpu-shader-disk-cache --disable-extensions --disable-background-networking --disable-sync";

/// Dedicated WebView2 user-data directory (`%LOCALAPPDATA%\G-Command\WebView2` on Windows)
/// so elevated Administrator sessions never pollute default or user-profile caches.
pub fn webview2_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local_app_data)
                .join("G-Command")
                .join("WebView2");
        }
    }
    if let Ok(xdg_cache) = std::env::var("XDG_CACHE_HOME") {
        return PathBuf::from(xdg_cache).join("g-command").join("webview");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".cache")
            .join("g-command")
            .join("webview");
    }
    PathBuf::from(".g-command-webview")
}

/// Aggressively trim the current process working set when minimizing or closing to tray.
///
/// Paired with destroying the `WebviewWindow` (`0 msedgewebview2.exe` processes), this
/// brings resident Gaming Tray Mode footprint down to ~8-15 MB RAM.
pub fn trim_working_set() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

        let proc_handle = GetCurrentProcess();
        let _ = K32EmptyWorkingSet(proc_handle);
        let _ = SetProcessWorkingSetSize(proc_handle, usize::MAX, usize::MAX);
    }
}

/// Return the current process working-set memory footprint in MiB (rounded to 1 decimal place).
pub fn get_process_memory_mb() -> f64 {
    #[cfg(windows)]
    {
        use std::mem::size_of;
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        unsafe {
            let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            counters.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let ok = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb);
            if ok != 0 {
                let mb = counters.WorkingSetSize as f64 / (1024.0 * 1024.0);
                return (mb * 10.0).round() / 10.0;
            }
        }
        0.0
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(statm) = std::fs::read_to_string("/proc/self/statm") {
            let mut parts = statm.split_whitespace();
            let _size_pages = parts.next();
            if let Some(rss_pages) = parts.next().and_then(|v| v.parse::<u64>().ok()) {
                let bytes = rss_pages.saturating_mul(4096);
                let mb = bytes as f64 / (1024.0 * 1024.0);
                return (mb * 10.0).round() / 10.0;
            }
        }
        0.0
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        0.0
    }
}

/// Check whether the current process is running with Administrator (UAC elevated) privileges.
pub fn is_elevated_admin() -> bool {
    #[cfg(windows)]
    {
        use std::mem::size_of;
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
            let mut out_len: u32 = 0;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut out_len,
            );
            let _ = CloseHandle(token);
            ok != 0 && elevation.TokenIsElevated != 0
        }
    }

    #[cfg(not(windows))]
    {
        false
    }
}

/// RAII named-mutex guard ensuring only a single G-Command daemon runs per machine.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for SingleInstanceGuard {}
#[cfg(windows)]
unsafe impl Sync for SingleInstanceGuard {}

impl SingleInstanceGuard {
    /// Acquire the `Global\GCommandSingleInstanceMutex` (falling back to `Local\...`).
    /// Returns `Err` if another instance of G-Command is already running.
    pub fn acquire() -> Result<Self, String> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
            use windows_sys::Win32::System::Threading::CreateMutexW;

            fn try_create(name: &str) -> Result<windows_sys::Win32::Foundation::HANDLE, u32> {
                let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                unsafe {
                    let handle = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
                    let err = GetLastError();
                    if handle.is_null() {
                        return Err(err);
                    }
                    if err == ERROR_ALREADY_EXISTS {
                        let _ = CloseHandle(handle);
                        return Err(ERROR_ALREADY_EXISTS);
                    }
                    Ok(handle)
                }
            }

            match try_create("Global\\GCommandSingleInstanceMutex") {
                Ok(handle) => Ok(Self { handle }),
                Err(ERROR_ALREADY_EXISTS) => {
                    Err("Another instance of G-Command is already running.".to_string())
                }
                Err(_) => match try_create("Local\\GCommandSingleInstanceMutex") {
                    Ok(handle) => Ok(Self { handle }),
                    Err(ERROR_ALREADY_EXISTS) => {
                        Err("Another instance of G-Command is already running.".to_string())
                    }
                    Err(code) => Err(format!(
                        "Failed to acquire single-instance mutex (Win32 error {code})"
                    )),
                },
            }
        }

        #[cfg(not(windows))]
        {
            Ok(Self {})
        }
    }
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                let _ = windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}
