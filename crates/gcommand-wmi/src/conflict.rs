//! Read-only Dell AWCC 5.x / 6.x service and background agent conflict detector.
//!
//! Strictly read-only: queries Windows Service Control Manager (`SC_MANAGER_CONNECT` /
//! `SERVICE_QUERY_STATUS` via `QueryServiceStatusEx`) and enumerates active executable
//! names via `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)`. Never stops, disables,
//! or terminates any service or process.

use gcommand_core::safety::{AWCC_PROCESS_NAMES, AWCC_SERVICE_NAMES};
use gcommand_core::types::{AwccConflictReport, AwccServiceStatus};

/// Scan Windows SCM services and running processes (read-only) for conflicting
/// Dell Alienware Command Center 5.x / 6.x services and background agents.
///
/// On non-Windows platforms, returns an empty report indicating no conflicts.
pub fn detect_awcc_conflicts() -> AwccConflictReport {
    #[cfg(windows)]
    {
        let services = windows_impl::query_awcc_services();
        let processes = windows_impl::snapshot_running_process_names();
        build_conflict_report(services, &processes)
    }

    #[cfg(not(windows))]
    {
        build_conflict_report(Vec::new(), &[])
    }
}

/// Pure-Rust conflict report builder from observed SCM service statuses and running process names.
///
/// Matches running processes case-insensitively against [`AWCC_PROCESS_NAMES`] and flags
/// `has_conflict = true` whenever any monitored AWCC service or background agent is running.
pub fn build_conflict_report(
    service_statuses: Vec<AwccServiceStatus>,
    running_process_names: &[String],
) -> AwccConflictReport {
    let running_services: Vec<String> = service_statuses
        .iter()
        .filter(|svc| svc.running)
        .map(|svc| svc.name.clone())
        .collect();

    let mut running_processes: Vec<String> = Vec::new();
    for &known in AWCC_PROCESS_NAMES {
        if let Some(matched) = running_process_names
            .iter()
            .find(|proc_name| proc_name.eq_ignore_ascii_case(known))
        {
            if !running_processes
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(matched))
            {
                running_processes.push(known.to_string());
            }
        }
    }

    let has_conflict = !running_services.is_empty() || !running_processes.is_empty();

    let summary = if !has_conflict {
        "No conflicting Dell AWCC services or background agents detected.".to_string()
    } else {
        let mut parts = Vec::new();
        if !running_services.is_empty() {
            parts.push(format!("services: {}", running_services.join(", ")));
        }
        if !running_processes.is_empty() {
            parts.push(format!("processes: {}", running_processes.join(", ")));
        }
        format!(
            "Dell Alienware Command Center conflict detected ({}). AWCC may override thermal profiles, fan speeds, and RGB lighting.",
            parts.join("; ")
        )
    };

    AwccConflictReport {
        has_conflict,
        running_services,
        installed_services: service_statuses,
        running_processes,
        summary,
    }
}

/// Return the canonical list of Dell AWCC service names scanned on Windows.
pub fn monitored_service_names() -> &'static [&'static str] {
    AWCC_SERVICE_NAMES
}

/// Return the canonical list of Dell AWCC process names scanned on Windows.
pub fn monitored_process_names() -> &'static [&'static str] {
    AWCC_PROCESS_NAMES
}

#[cfg(windows)]
mod windows_impl {
    use std::ffi::OsString;
    use std::mem::size_of;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    use gcommand_core::safety::AWCC_SERVICE_NAMES;
    use gcommand_core::types::AwccServiceStatus;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_HANDLE,
        SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_CONTINUE_PENDING, SERVICE_QUERY_STATUS,
        SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS_PROCESS,
    };

    struct ScHandleGuard(SC_HANDLE);

    impl Drop for ScHandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseServiceHandle(self.0);
                }
            }
        }
    }

    struct HandleGuard(HANDLE);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn query_awcc_services() -> Vec<AwccServiceStatus> {
        let scm = unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) };
        let Ok(scm_handle) = scm else {
            return Vec::new();
        };
        let _scm_guard = ScHandleGuard(scm_handle);

        let mut results = Vec::with_capacity(AWCC_SERVICE_NAMES.len());

        for &service_name in AWCC_SERVICE_NAMES {
            let wide_name = to_wide_null(service_name);
            let svc = unsafe {
                OpenServiceW(
                    scm_handle,
                    PCWSTR::from_raw(wide_name.as_ptr()),
                    SERVICE_QUERY_STATUS,
                )
            };

            match svc {
                Ok(svc_handle) => {
                    let _svc_guard = ScHandleGuard(svc_handle);
                    let mut buf = [0u8; size_of::<SERVICE_STATUS_PROCESS>()];
                    let mut bytes_needed: u32 = 0;

                    let query_ok = unsafe {
                        QueryServiceStatusEx(
                            svc_handle,
                            SC_STATUS_PROCESS_INFO,
                            Some(&mut buf),
                            &mut bytes_needed,
                        )
                    }
                    .is_ok();

                    let running = if query_ok {
                        // SAFETY: `buf` is sized identically to `SERVICE_STATUS_PROCESS` and was
                        // populated by `QueryServiceStatusEx` for `SC_STATUS_PROCESS_INFO`.
                        let status: SERVICE_STATUS_PROCESS =
                            unsafe { std::ptr::read_unaligned(buf.as_ptr().cast()) };
                        matches!(
                            status.dwCurrentState,
                            SERVICE_RUNNING | SERVICE_START_PENDING | SERVICE_CONTINUE_PENDING
                        )
                    } else {
                        false
                    };

                    results.push(AwccServiceStatus {
                        name: service_name.to_string(),
                        installed: true,
                        running,
                    });
                }
                Err(_) => {
                    results.push(AwccServiceStatus {
                        name: service_name.to_string(),
                        installed: false,
                        running: false,
                    });
                }
            }
        }

        results
    }

    pub fn snapshot_running_process_names() -> Vec<String> {
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        let Ok(handle) = snap else {
            return Vec::new();
        };
        if handle == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let _guard = HandleGuard(handle);

        let mut names = Vec::new();
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        let first_ok = unsafe { Process32FirstW(handle, &mut entry) }.is_ok();
        if !first_ok {
            return names;
        }

        loop {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = OsString::from_wide(&entry.szExeFile[..len])
                .to_string_lossy()
                .into_owned();
            if !exe.is_empty() {
                names.push(exe);
            }

            if unsafe { Process32NextW(handle, &mut entry) }.is_err() {
                break;
            }
        }

        names
    }
}
