//! Sanitized hardware & software diagnostics report builder and JSON exporter.
//!
//! Strips Windows/Linux usernames, hostnames, home directory paths, Dell Service Tags,
//! and serial numbers so users can safely attach exported JSON reports to GitHub Issues.

use std::fs;
use std::path::Path;

use gcommand_core::{
    current_timestamp_ms, default_zone_config_for_model, CoreError, CoreResult, DiagnosticReport,
    HardwareBackend, RgbState, TelemetrySnapshot, ThermalMode, CURRENT_CONFIG_SCHEMA_VERSION,
};

/// Redaction placeholder inserted whenever PII or hardware serial tokens are scrubbed.
pub const REDACTED_TOKEN: &str = "<REDACTED>";

/// Build a sanitized [`DiagnosticReport`] from any [`HardwareBackend`] (live or mock).
///
/// Tolerates partial subsystem unavailability (e.g., non-Dell PC without AWCC WMI or
/// laptop without an NVIDIA dGPU) by recording clear diagnostic notes instead of aborting.
pub fn build_diagnostic_report(
    backend: &dyn HardwareBackend,
    extra_notes: Vec<String>,
) -> CoreResult<DiagnosticReport> {
    let capabilities = backend.probe_hardware()?;
    let mut notes = extra_notes;

    let telemetry = match backend.read_snapshot(None, None) {
        Ok(snap) => snap,
        Err(err) => {
            notes.push(format!(
                "Telemetry snapshot unavailable (partial hardware fallback): {err}"
            ));
            TelemetrySnapshot {
                timestamp_ms: current_timestamp_ms(),
                cpu_temp_c: None,
                gpu_temp_c: None,
                ambient_temp_c: None,
                cpu_fan_rpm: None,
                gpu_fan_rpm: None,
                cpu_fan_percent: None,
                gpu_fan_percent: None,
                fans: Vec::new(),
                active_mode: ThermalMode::Balanced,
                g_mode_active: false,
                full_speed_active: false,
                tcc_offset_c: None,
                gpu_core_clock_mhz: None,
                gpu_mem_clock_mhz: None,
                gpu_utilization_percent: None,
                gpu_power_watts: None,
                gpu_core_offset_mhz: 0,
                gpu_mem_offset_mhz: 0,
                dgpu_sleeping: false,
                on_ac_power: backend.is_on_ac_power(),
                active_profile_id: None,
                detected_game: None,
            }
        }
    };

    let active_power_plan = backend.overclock().get_power_plan().unwrap_or_default();
    let active_cpu_boost = backend.overclock().get_cpu_boost_mode().unwrap_or_default();

    let rgb_state = RgbState {
        zone_config: default_zone_config_for_model(&capabilities.device_model),
        ..RgbState::default()
    };

    if capabilities.is_mock {
        notes.push("Generated using MockHardwareSuite (--mock mode).".to_string());
    }
    if let (Some(vid), Some(pid)) = (capabilities.rgb.vid, capabilities.rgb.pid) {
        notes.push(format!(
            "Detected RGB HID interface: VID=0x{vid:04X} PID=0x{pid:04X} ({})",
            capabilities.rgb.protocol_name
        ));
    } else {
        notes.push(format!(
            "RGB HID interface: {} (zones={})",
            capabilities.rgb.protocol_name, capabilities.rgb.zone_count
        ));
    }
    notes.push(format!(
        "WMI Thermal table: {:?} (supported={}, fans={}, sensors={})",
        capabilities.thermal.table_kind,
        capabilities.thermal.supported,
        capabilities.thermal.fan_count,
        capabilities.thermal.sensor_count
    ));
    notes.push(format!(
        "NVAPI GPU: {} (available={}, oc_supported={}, voltage_locked={})",
        capabilities
            .gpu
            .gpu_name
            .as_deref()
            .unwrap_or("None detected"),
        capabilities.gpu.nvapi_available,
        capabilities.gpu.supports_oc,
        capabilities.gpu.limits.voltage_locked
    ));

    let mut report = DiagnosticReport {
        schema_version: CURRENT_CONFIG_SCHEMA_VERSION,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        generated_at_ms: current_timestamp_ms(),
        os_info: format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
        capabilities,
        telemetry,
        rgb_state,
        active_power_plan,
        active_cpu_boost,
        notes,
        sanitized: true,
    };

    sanitize_diagnostic_report(&mut report);
    Ok(report)
}

/// Scrub usernames, hostnames, home paths, Dell Service Tags, and serial numbers in-place.
pub fn sanitize_diagnostic_report(report: &mut DiagnosticReport) {
    let env_secrets = collect_env_sensitive_tokens();
    sanitize_diagnostic_report_with_tokens(report, &env_secrets);
}

/// Deterministic sanitizer accepting an explicit list of sensitive tokens (used by unit tests).
pub fn sanitize_diagnostic_report_with_tokens(
    report: &mut DiagnosticReport,
    sensitive_tokens: &[String],
) {
    let scrub = |value: &mut String| {
        *value = sanitize_text(value, sensitive_tokens);
    };

    scrub(&mut report.os_info);
    scrub(&mut report.capabilities.device_model);
    scrub(&mut report.capabilities.bios_version);
    scrub(&mut report.capabilities.rgb.protocol_name);
    if let Some(gpu_name) = &mut report.capabilities.gpu.gpu_name {
        scrub(gpu_name);
    }
    for step in &mut report.capabilities.bios_oc.unlock_instructions {
        scrub(step);
    }
    scrub(&mut report.capabilities.awcc_conflicts.summary);
    for svc in &mut report.capabilities.awcc_conflicts.running_services {
        scrub(svc);
    }
    for proc_name in &mut report.capabilities.awcc_conflicts.running_processes {
        scrub(proc_name);
    }
    for fan in &mut report.telemetry.fans {
        scrub(&mut fan.name);
    }
    if let Some(profile_id) = &mut report.telemetry.active_profile_id {
        scrub(profile_id);
    }
    if let Some(game) = &mut report.telemetry.detected_game {
        scrub(game);
    }
    for note in &mut report.notes {
        scrub(note);
    }
    report.sanitized = true;
}

/// Scrub PII and hardware serial markers from an arbitrary string.
pub fn sanitize_text(input: &str, sensitive_tokens: &[String]) -> String {
    let mut out = input.to_string();

    // 1. Scrub OS user directory paths (C:\Users\<name>, /home/<name>, /Users/<name>)
    out = scrub_path_prefix_case_insensitive(&out, r"c:\users\", '\\');
    out = scrub_path_prefix_case_insensitive(&out, "c:/users/", '/');
    out = scrub_path_prefix_case_insensitive(&out, "/home/", '/');
    out = scrub_path_prefix_case_insensitive(&out, "/users/", '/');

    // 2. Scrub explicit serial number / Dell Service Tag key-value fields
    for label in [
        "service tag:",
        "service_tag:",
        "servicetag:",
        "service tag=",
        "service_tag=",
        "servicetag=",
        "serial number:",
        "serial_number:",
        "serialnumber:",
        "serial number=",
        "serial_number=",
        "serialnumber=",
        "s/n:",
        "s/n=",
    ] {
        out = scrub_labeled_value(&out, label);
    }

    // 3. Scrub environment-derived usernames, hostnames, and profile paths (longest first)
    let mut sorted_tokens: Vec<&str> = sensitive_tokens
        .iter()
        .map(String::as_str)
        .filter(|t| t.len() >= 3)
        .collect();
    sorted_tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
    sorted_tokens.dedup();

    for token in sorted_tokens {
        out = replace_case_insensitive(&out, token, REDACTED_TOKEN);
    }

    out
}

/// Write a sanitized [`DiagnosticReport`] as pretty-printed JSON to `path`.
pub fn write_diagnostic_report(report: &DiagnosticReport, path: &Path) -> CoreResult<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let json = serde_json::to_string_pretty(report)
        .map_err(|e| CoreError::ConfigError(format!("failed to serialize diagnostics: {e}")))?;

    fs::write(path, json)?;
    Ok(())
}

fn collect_env_sensitive_tokens() -> Vec<String> {
    let mut tokens = Vec::new();
    for var in [
        "USERPROFILE",
        "HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "COMPUTERNAME",
        "HOSTNAME",
        "USERNAME",
        "USER",
        "LOGNAME",
    ] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if trimmed.len() >= 3 {
                tokens.push(trimmed.to_string());
            }
        }
    }
    tokens
}

fn scrub_path_prefix_case_insensitive(input: &str, prefix_lower: &str, sep: char) -> String {
    let lower = input.to_ascii_lowercase();
    let mut result = String::with_capacity(input.len());
    let mut cursor = 0usize;

    while let Some(rel_idx) = lower[cursor..].find(prefix_lower) {
        let start = cursor + rel_idx;
        let after_prefix = start + prefix_lower.len();
        result.push_str(&input[cursor..after_prefix]);

        let rest = &input[after_prefix..];
        let seg_len = rest
            .find(|c: char| c == sep || c == '/' || c == '\\' || c.is_whitespace() || c == '"')
            .unwrap_or(rest.len());

        if seg_len > 0 {
            result.push_str(REDACTED_TOKEN);
            cursor = after_prefix + seg_len;
        } else {
            cursor = after_prefix;
        }
    }

    result.push_str(&input[cursor..]);
    result
}

fn scrub_labeled_value(input: &str, label_lower: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut result = String::with_capacity(input.len());
    let mut cursor = 0usize;

    while let Some(rel_idx) = lower[cursor..].find(label_lower) {
        let start = cursor + rel_idx;
        let after_label = start + label_lower.len();
        result.push_str(&input[cursor..after_label]);

        let rest = &input[after_label..];
        let ws_len = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        result.push_str(&rest[..ws_len]);

        let val_rest = &rest[ws_len..];
        let val_len = val_rest
            .find(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == ')' || c == ']')
            .unwrap_or(val_rest.len());

        if val_len > 0 {
            result.push_str(REDACTED_TOKEN);
            cursor = after_label + ws_len + val_len;
        } else {
            cursor = after_label + ws_len;
        }
    }

    result.push_str(&input[cursor..]);
    result
}

fn replace_case_insensitive(input: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return input.to_string();
    }
    let lower_input = input.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();
    if lower_input.len() != input.len() {
        // Fallback to exact replacement if non-ASCII case folding changes byte lengths.
        return input.replace(needle, replacement);
    }

    let mut result = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some(rel_idx) = lower_input[cursor..].find(&lower_needle) {
        let start = cursor + rel_idx;
        result.push_str(&input[cursor..start]);
        result.push_str(replacement);
        cursor = start + lower_needle.len();
    }
    result.push_str(&input[cursor..]);
    result
}

#[cfg(test)]
mod tests {
    use gcommand_core::MockHardwareSuite;

    use super::*;

    #[test]
    fn sanitizer_strips_usernames_hostnames_paths_and_service_tags() {
        let tokens = vec![
            "GamerAlex".to_string(),
            "DESKTOP-G15PRO".to_string(),
            r"C:\Users\GamerAlex".to_string(),
        ];
        let raw = r"Host DESKTOP-G15PRO user GamerAlex at C:\Users\GamerAlex\AppData Service Tag: 7X9K2P1 SerialNumber=CN0ABC12345 /home/linuxdev/logs";
        let clean = sanitize_text(raw, &tokens);

        assert!(!clean.contains("GamerAlex"));
        assert!(!clean.contains("DESKTOP-G15PRO"));
        assert!(!clean.contains("7X9K2P1"));
        assert!(!clean.contains("CN0ABC12345"));
        assert!(!clean.contains("linuxdev"));
        assert!(clean.contains(REDACTED_TOKEN));
    }

    #[test]
    fn build_diagnostic_report_on_mock_is_sanitized_and_complete() {
        let mock = MockHardwareSuite::new();
        let report = build_diagnostic_report(
            &mock,
            vec!["Service Tag: 9A8B7C6 on /home/secretuser/test".to_string()],
        )
        .expect("build report");

        assert!(report.sanitized);
        assert_eq!(report.capabilities.device_model, "Dell G15 5530");
        assert_eq!(report.capabilities.bios_version, "1.18.0");
        assert_eq!(report.capabilities.rgb.vid, Some(0x187C));
        assert_eq!(report.capabilities.rgb.pid, Some(0x0551));
        assert!(report.capabilities.gpu.nvapi_available);
        assert!(report.capabilities.gpu.limits.voltage_locked);

        let serialized = serde_json::to_string(&report).expect("serialize");
        assert!(!serialized.contains("9A8B7C6"));
        assert!(!serialized.contains("secretuser"));
    }
}
