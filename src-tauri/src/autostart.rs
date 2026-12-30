//! Windows Task Scheduler elevated autostart helper.
//!
//! Windows silently skips `HKCU\...\Run` entries for UAC-elevated (`requireAdministrator`)
//! binaries. Using an `ONLOGON` scheduled task with `/RL HIGHEST` starts G-Command cleanly
//! at login in `--minimized` (0 MB WebView2 tray) mode without a UAC prompt.

#[cfg(windows)]
const TASK_NAME: &str = "G-Command";

/// Synchronize the Windows Task Scheduler logon task with `enabled`.
pub fn sync_autostart(enabled: bool) -> Result<(), String> {
    if enabled {
        enable_autostart()
    } else {
        disable_autostart()
    }
}

/// Register or update the elevated `G-Command` logon task starting minimized to tray.
pub fn enable_autostart() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let exe_path = std::env::current_exe()
            .map_err(|e| format!("failed to resolve current executable path: {e}"))?;
        let task_cmd = format!("\"{}\" --minimized", exe_path.display());

        let output = Command::new("schtasks.exe")
            .args([
                "/Create", "/TN", TASK_NAME, "/TR", &task_cmd, "/SC", "ONLOGON", "/RL", "HIGHEST",
                "/F",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("failed to execute schtasks.exe: {e}"))?;

        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            Err(format!(
                "schtasks /Create failed: {} {}",
                stderr.trim(),
                stdout.trim()
            ))
        }
    }

    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Remove the `G-Command` logon task if present.
pub fn disable_autostart() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let output = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("failed to execute schtasks.exe: {e}"))?;

        // Ignore "cannot find the file specified" if the task was already absent.
        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).to_lowercase();
            if stderr.contains("cannot find") || stderr.contains("does not exist") {
                Ok(())
            } else {
                Err(format!("schtasks /Delete failed: {}", stderr.trim()))
            }
        }
    }

    #[cfg(not(windows))]
    {
        Ok(())
    }
}
