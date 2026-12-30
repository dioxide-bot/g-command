//! Anti-cheat-safe read-only process watcher using Win32 Toolhelp32 snapshots.
//!
//! # Anti-Cheat Compliance (Riot Vanguard & Valve Anti-Cheat)
//! On Windows, [`ToolhelpProcessProvider`] uses **exclusively** read-only
//! `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)` with `Process32FirstW` /
//! `Process32NextW` to read `PROCESSENTRY32W.szExeFile`. It never opens handles
//! to game processes, never reads process memory, installs zero hooks, and loads
//! zero kernel drivers.

use std::sync::RwLock;

use gcommand_core::{CoreError, CoreResult, GameProfile, GameWatcher};

/// Abstraction over OS process enumeration for deterministic cross-platform testing.
pub trait ProcessSnapshotProvider: Send + Sync {
    /// Return a snapshot of currently running executable base names
    /// (e.g., `"VALORANT-Win64-Shipping.exe"`, `"cs2.exe"`).
    fn list_process_names(&self) -> CoreResult<Vec<String>>;
}

/// Extract the clean executable basename from a raw process name or full path.
///
/// Handles both Windows (`\`) and POSIX (`/`) separators and trims whitespace.
pub fn normalize_exe_basename(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .map(str::trim)
        .unwrap_or(trimmed)
}

/// Case-insensitive comparison of two executable names (normalizing any path prefixes).
pub fn exe_names_match(running_exe: &str, target_exe: &str) -> bool {
    let running = normalize_exe_basename(running_exe);
    let target = normalize_exe_basename(target_exe);
    !running.is_empty() && !target.is_empty() && running.eq_ignore_ascii_case(target)
}

/// Decode a null-terminated UTF-16 `PROCESSENTRY32W.szExeFile` buffer into a clean basename.
pub fn decode_utf16_exe_name(raw: &[u16]) -> Option<String> {
    let len = raw.iter().position(|&ch| ch == 0).unwrap_or(raw.len());
    if len == 0 {
        return None;
    }
    let decoded = String::from_utf16_lossy(&raw[..len]);
    let base = normalize_exe_basename(&decoded);
    if base.is_empty() {
        None
    } else {
        Some(base.to_string())
    }
}

/// Production process snapshot provider backed by Win32 `CreateToolhelp32Snapshot` on Windows
/// and a safe empty fallback on non-Windows hosts.
#[derive(Debug, Default, Clone, Copy)]
pub struct ToolhelpProcessProvider;

impl ToolhelpProcessProvider {
    pub const fn new() -> Self {
        Self
    }
}

#[cfg(windows)]
mod win32_impl {
    use std::mem::size_of;

    use gcommand_core::{CoreError, CoreResult};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    use super::decode_utf16_exe_name;

    /// RAII guard guaranteeing the Toolhelp32 snapshot handle is always closed.
    struct SnapshotHandle(HANDLE);

    impl Drop for SnapshotHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: `self.0` is a valid handle returned by `CreateToolhelp32Snapshot`.
                let _ = unsafe { CloseHandle(self.0) };
            }
        }
    }

    /// Enumerate all running process executable basenames via read-only Toolhelp32 snapshot.
    pub fn enumerate_processes() -> CoreResult<Vec<String>> {
        // SAFETY: Read-only OS process table snapshot; takes no process handles or privileges.
        let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(|err| {
            CoreError::Internal(format!("CreateToolhelp32Snapshot failed: {err}"))
        })?;
        if handle.is_invalid() {
            return Err(CoreError::Internal(
                "CreateToolhelp32Snapshot returned INVALID_HANDLE_VALUE".to_string(),
            ));
        }
        let guard = SnapshotHandle(handle);

        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        let mut names = Vec::with_capacity(128);

        // SAFETY: `guard.0` is a valid Toolhelp32 snapshot and `entry.dwSize` is initialized.
        if unsafe { Process32FirstW(guard.0, &mut entry) }.is_ok() {
            loop {
                if let Some(name) = decode_utf16_exe_name(&entry.szExeFile) {
                    names.push(name);
                }
                // SAFETY: Continuing iteration over the same valid snapshot handle.
                if unsafe { Process32NextW(guard.0, &mut entry) }.is_err() {
                    break;
                }
            }
        }

        Ok(names)
    }
}

impl ProcessSnapshotProvider for ToolhelpProcessProvider {
    fn list_process_names(&self) -> CoreResult<Vec<String>> {
        #[cfg(windows)]
        {
            win32_impl::enumerate_processes()
        }
        #[cfg(not(windows))]
        {
            Ok(Vec::new())
        }
    }
}

/// Thread-safe mock process provider for deterministic unit & integration tests.
#[derive(Debug, Default)]
pub struct MockProcessProvider {
    processes: RwLock<Vec<String>>,
    fail_with: RwLock<Option<String>>,
}

impl MockProcessProvider {
    /// Create an empty mock process provider.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a mock process provider seeded with initial process names.
    pub fn with_processes<I, S>(processes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            processes: RwLock::new(processes.into_iter().map(Into::into).collect()),
            fail_with: RwLock::new(None),
        }
    }

    /// Replace the entire list of simulated running processes.
    pub fn set_processes<I, S>(&self, processes: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        if let Ok(mut guard) = self.processes.write() {
            *guard = processes.into_iter().map(Into::into).collect();
        }
    }

    /// Add a process name to the simulated running process list.
    pub fn add_process(&self, name: impl Into<String>) {
        if let Ok(mut guard) = self.processes.write() {
            guard.push(name.into());
        }
    }

    /// Remove all processes matching `name` (case-insensitive).
    pub fn remove_process(&self, name: &str) {
        if let Ok(mut guard) = self.processes.write() {
            guard.retain(|existing| !exe_names_match(existing, name));
        }
    }

    /// Clear all simulated running processes.
    pub fn clear(&self) {
        if let Ok(mut guard) = self.processes.write() {
            guard.clear();
        }
    }

    /// Inject a simulated enumeration error (pass `None` to clear).
    pub fn set_error(&self, message: Option<String>) {
        if let Ok(mut guard) = self.fail_with.write() {
            *guard = message;
        }
    }
}

impl ProcessSnapshotProvider for MockProcessProvider {
    fn list_process_names(&self) -> CoreResult<Vec<String>> {
        if let Ok(err_guard) = self.fail_with.read() {
            if let Some(msg) = err_guard.as_ref() {
                return Err(CoreError::Internal(msg.clone()));
            }
        }
        let guard = self
            .processes
            .read()
            .map_err(|_| CoreError::Internal("mock process provider lock poisoned".to_string()))?;
        Ok(guard
            .iter()
            .map(|name| normalize_exe_basename(name).to_string())
            .filter(|name| !name.is_empty())
            .collect())
    }
}

/// Read-only game process watcher implementing [`GameWatcher`].
///
/// Defaults to [`ToolhelpProcessProvider`] (Win32 `CreateToolhelp32Snapshot` on Windows,
/// empty list on non-Windows) and accepts any [`ProcessSnapshotProvider`] such as
/// [`MockProcessProvider`] for unit tests.
#[derive(Debug)]
pub struct ToolhelpGameWatcher<P: ProcessSnapshotProvider = ToolhelpProcessProvider> {
    provider: P,
}

impl Default for ToolhelpGameWatcher<ToolhelpProcessProvider> {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolhelpGameWatcher<ToolhelpProcessProvider> {
    /// Create a production read-only Toolhelp32 game watcher.
    pub const fn new() -> Self {
        Self {
            provider: ToolhelpProcessProvider::new(),
        }
    }
}

impl<P: ProcessSnapshotProvider> ToolhelpGameWatcher<P> {
    /// Create a watcher backed by a custom [`ProcessSnapshotProvider`] (e.g., [`MockProcessProvider`]).
    pub const fn with_provider(provider: P) -> Self {
        Self { provider }
    }

    /// Borrow the underlying process snapshot provider.
    pub const fn provider(&self) -> &P {
        &self.provider
    }

    /// Find all enabled [`GameProfile`]s currently matching at least one running process,
    /// preserving the order of `profiles`.
    pub fn find_all_matching_profiles<'a>(
        &self,
        profiles: &'a [GameProfile],
    ) -> CoreResult<Vec<(&'a GameProfile, String)>> {
        let running = self.running_process_names()?;
        Ok(match_all_profiles(profiles, &running))
    }
}

impl<P: ProcessSnapshotProvider> GameWatcher for ToolhelpGameWatcher<P> {
    fn running_process_names(&self) -> CoreResult<Vec<String>> {
        self.provider.list_process_names()
    }

    fn find_matching_profile<'a>(
        &self,
        profiles: &'a [GameProfile],
    ) -> CoreResult<Option<(&'a GameProfile, String)>> {
        let running = self.running_process_names()?;
        Ok(match_all_profiles(profiles, &running).into_iter().next())
    }
}

/// Match all enabled profiles against a snapshot of running executable names (case-insensitive).
pub fn match_all_profiles<'a>(
    profiles: &'a [GameProfile],
    running_processes: &[String],
) -> Vec<(&'a GameProfile, String)> {
    let mut matches = Vec::new();
    for profile in profiles {
        if !profile.enabled || profile.executables.is_empty() {
            continue;
        }
        for target_exe in &profile.executables {
            if let Some(matched) = running_processes
                .iter()
                .find(|proc_name| exe_names_match(proc_name, target_exe))
            {
                matches.push((profile, normalize_exe_basename(matched).to_string()));
                break;
            }
        }
    }
    matches
}
