//! End-to-end integration tests for `gcommand-cli` exercising `--mock` commands
//! both via the compiled CLI binary and stateful in-process dispatch.

use std::fs;
use std::process::Command;

use clap::Parser;
use gcommand_cli::{run_cli, Cli};
use gcommand_core::{
    DiagnosticReport, MockHardwareSuite, OverclockController, PowerBoostMode, RgbColor,
    ThermalController, ThermalMode, ThermalTableKind,
};
use serde_json::Value;
use tempfile::tempdir;

fn run_bin(args: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_gcommand-cli"))
        .args(args)
        .output()
        .expect("failed to execute gcommand-cli binary");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (output.status.success(), stdout, stderr)
}

#[test]
fn cli_binary_status_json_and_human_mode() {
    let (ok, stdout, stderr) = run_bin(&["--mock", "--json", "status"]);
    assert!(ok, "status --json failed: {stderr}");

    let v: Value = serde_json::from_str(&stdout).expect("valid JSON from status --json");
    assert_eq!(v["capabilities"]["isMock"], true);
    assert_eq!(v["capabilities"]["deviceModel"], "Dell G15 5530");
    assert_eq!(v["capabilities"]["biosVersion"], "1.18.0");
    assert_eq!(v["capabilities"]["thermal"]["tableKind"], "ustt");
    assert_eq!(v["capabilities"]["rgb"]["vid"], 0x187C);
    assert_eq!(v["capabilities"]["rgb"]["pid"], 0x0551);
    assert_eq!(v["telemetry"]["activeMode"], "balanced");
    assert_eq!(v["telemetry"]["gModeActive"], false);
    assert!(v["telemetry"]["cpuTempC"].as_f64().is_some());
    assert!(v["telemetry"]["gpuTempC"].as_f64().is_some());
    assert!(v["telemetry"]["cpuFanRpm"].as_u64().is_some());
    assert!(v["telemetry"]["gpuFanRpm"].as_u64().is_some());
    assert_eq!(v["biosOc"]["status"], "enabled");
    assert_eq!(v["awccConflicts"]["hasConflict"], false);

    // Human-readable output includes key sections
    let (ok_txt, stdout_txt, stderr_txt) = run_bin(&["--mock", "status"]);
    assert!(ok_txt, "status text failed: {stderr_txt}");
    assert!(stdout_txt.contains("Dell G15 5530"));
    assert!(stdout_txt.contains("Thermal Mode"));
    assert!(stdout_txt.contains("Fan RPMs"));
    assert!(stdout_txt.contains("TCC Offset"));
    assert!(stdout_txt.contains("BIOS OC"));
    assert!(stdout_txt.contains("AWCC Check"));
}

#[test]
fn cli_binary_gmode_on_off_toggle() {
    let (ok_on, out_on, err_on) = run_bin(&["--mock", "--json", "gmode", "on"]);
    assert!(ok_on, "gmode on failed: {err_on}");
    let v_on: Value = serde_json::from_str(&out_on).unwrap();
    assert_eq!(v_on["gModeActive"], true);
    assert_eq!(v_on["activeMode"], "gMode");

    let (ok_off, out_off, err_off) = run_bin(&["--mock", "--json", "gmode", "off"]);
    assert!(ok_off, "gmode off failed: {err_off}");
    let v_off: Value = serde_json::from_str(&out_off).unwrap();
    assert_eq!(v_off["gModeActive"], false);
    assert_eq!(v_off["activeMode"], "balanced");

    let (ok_tog, out_tog, err_tog) = run_bin(&["--mock", "--json", "gmode", "toggle"]);
    assert!(ok_tog, "gmode toggle failed: {err_tog}");
    let v_tog: Value = serde_json::from_str(&out_tog).unwrap();
    assert_eq!(v_tog["gModeActive"], true);
}

#[test]
fn cli_binary_thermal_modes_and_manual_fan_boost() {
    let (ok_perf, out_perf, err_perf) = run_bin(&["--mock", "--json", "thermal", "performance"]);
    assert!(ok_perf, "thermal performance failed: {err_perf}");
    let v_perf: Value = serde_json::from_str(&out_perf).unwrap();
    assert_eq!(v_perf["activeMode"], "balancedPerformance");

    let (ok_fs, out_fs, err_fs) = run_bin(&["--mock", "--json", "thermal", "full-speed"]);
    assert!(ok_fs, "thermal full-speed failed: {err_fs}");
    let v_fs: Value = serde_json::from_str(&out_fs).unwrap();
    assert_eq!(v_fs["fullSpeedActive"], true);

    let (ok_cust, out_cust, err_cust) = run_bin(&[
        "--mock",
        "--json",
        "thermal",
        "custom",
        "--cpu-boost",
        "85",
        "--gpu-boost",
        "75",
    ]);
    assert!(ok_cust, "thermal custom boost failed: {err_cust}");
    let v_cust: Value = serde_json::from_str(&out_cust).unwrap();
    assert_eq!(v_cust["activeMode"], "custom");
    assert_eq!(v_cust["cpuBoostApplied"], 85);
    assert_eq!(v_cust["gpuBoostApplied"], 75);
}

#[test]
fn cli_binary_rgb_static_effect_and_identify() {
    let (ok_s, out_s, err_s) = run_bin(&[
        "--mock",
        "--json",
        "rgb",
        "static",
        "#00E5FF",
        "--zone",
        "all",
        "--brightness",
        "80",
    ]);
    assert!(ok_s, "rgb static failed: {err_s}");
    let v_s: Value = serde_json::from_str(&out_s).unwrap();
    assert_eq!(v_s["action"], "static");
    assert_eq!(v_s["brightness"], 80);
    assert_eq!(v_s["colors"][0], "#00E5FF");
    assert_eq!(v_s["zoneIds"], serde_json::json!([8, 9, 10, 11]));

    let (ok_e, out_e, err_e) = run_bin(&[
        "--mock",
        "--json",
        "rgb",
        "effect",
        "breathing",
        "--color",
        "#FF2A4B",
        "--brightness",
        "90",
        "--speed",
        "7",
    ]);
    assert!(ok_e, "rgb effect failed: {err_e}");
    let v_e: Value = serde_json::from_str(&out_e).unwrap();
    assert_eq!(v_e["action"], "effect");
    assert_eq!(v_e["effect"]["type"], "breathing");
    assert_eq!(v_e["effect"]["speed"], 7);

    let (ok_off, out_off, err_off) = run_bin(&["--mock", "--json", "rgb", "effect", "off"]);
    assert!(ok_off, "rgb effect off failed: {err_off}");
    let v_off: Value = serde_json::from_str(&out_off).unwrap();
    assert_eq!(v_off["effect"]["type"], "off");
    assert_eq!(v_off["brightness"], 0);

    let (ok_id, out_id, err_id) = run_bin(&["--mock", "--json", "rgb", "identify"]);
    assert!(ok_id, "rgb identify failed: {err_id}");
    let v_id: Value = serde_json::from_str(&out_id).unwrap();
    assert_eq!(v_id["zoneIds"], serde_json::json!([8, 9, 10, 11]));
    assert_eq!(v_id["zones"].as_array().unwrap().len(), 4);
    assert_eq!(v_id["zones"][0]["colorName"], "Red");
    assert_eq!(v_id["zones"][1]["colorName"], "Green");
    assert_eq!(v_id["zones"][2]["colorName"], "Blue");
    assert_eq!(v_id["zones"][3]["colorName"], "Amber");
}

#[test]
fn cli_binary_oc_clamping_confirmation_and_reset() {
    // Without --confirm: prints warning and does NOT apply, while computing clamped values
    let (ok_warn, out_warn, err_warn) = run_bin(&[
        "--mock", "--json", "oc", "set", "--core", "999", "--mem", "1500",
    ]);
    assert!(ok_warn, "oc set without confirm failed: {err_warn}");
    let v_warn: Value = serde_json::from_str(&out_warn).unwrap();
    assert_eq!(v_warn["applied"], false);
    assert_eq!(v_warn["confirmationRequired"], true);
    assert_eq!(v_warn["wasClamped"], true);
    assert_eq!(v_warn["clamped"]["coreOffsetMhz"], 200);
    assert_eq!(v_warn["clamped"]["memOffsetMhz"], 600);
    assert_eq!(v_warn["limits"]["voltageLocked"], true);

    // With --confirm and negative/out-of-range offsets: strictly clamped & applied
    let (ok_set, out_set, err_set) = run_bin(&[
        "--mock",
        "--json",
        "oc",
        "set",
        "--core",
        "-900",
        "--mem",
        "-1200",
        "--confirm",
    ]);
    assert!(ok_set, "oc set --confirm failed: {err_set}");
    let v_set: Value = serde_json::from_str(&out_set).unwrap();
    assert_eq!(v_set["applied"], true);
    assert_eq!(v_set["confirmationRequired"], false);
    assert_eq!(v_set["wasClamped"], true);
    // MockHardwareSuite driver core min is -250 (stricter than hard -300), mem min is -500
    assert_eq!(v_set["clamped"]["coreOffsetMhz"], -250);
    assert_eq!(v_set["clamped"]["memOffsetMhz"], -500);

    // Emergency reset to 0 / 0 MHz stock
    let (ok_rst, out_rst, err_rst) = run_bin(&["--mock", "--json", "oc", "reset"]);
    assert!(ok_rst, "oc reset failed: {err_rst}");
    let v_rst: Value = serde_json::from_str(&out_rst).unwrap();
    assert_eq!(v_rst["reset"], true);
    assert_eq!(v_rst["offsets"]["coreOffsetMhz"], 0);
    assert_eq!(v_rst["offsets"]["memOffsetMhz"], 0);

    // oc status
    let (ok_st, out_st, err_st) = run_bin(&["--mock", "--json", "oc", "status"]);
    assert!(ok_st, "oc status failed: {err_st}");
    let v_st: Value = serde_json::from_str(&out_st).unwrap();
    assert_eq!(v_st["gpu"]["nvapiAvailable"], true);
    assert_eq!(v_st["gpu"]["limits"]["voltageLocked"], true);
}

#[test]
fn cli_binary_tcc_boost_and_profiles() {
    let (ok_tcc, out_tcc, err_tcc) = run_bin(&["--mock", "--json", "tcc", "10"]);
    assert!(ok_tcc, "tcc 10 failed: {err_tcc}");
    let v_tcc: Value = serde_json::from_str(&out_tcc).unwrap();
    assert_eq!(v_tcc["appliedOffsetC"], 10);
    assert_eq!(v_tcc["effectiveLimitC"], 90);

    // Out-of-range TCC (> 15) rejected by clap
    let (ok_bad_tcc, _, _) = run_bin(&["--mock", "tcc", "20"]);
    assert!(!ok_bad_tcc);

    let (ok_boost, out_boost, err_boost) = run_bin(&["--mock", "--json", "boost", "aggressive"]);
    assert!(ok_boost, "boost aggressive failed: {err_boost}");
    let v_boost: Value = serde_json::from_str(&out_boost).unwrap();
    assert_eq!(v_boost["cpuBoostMode"], "aggressive");
    assert_eq!(v_boost["index"], 2);

    let (ok_list, out_list, err_list) = run_bin(&["--mock", "--json", "profiles", "list"]);
    assert!(ok_list, "profiles list failed: {err_list}");
    let v_list: Value = serde_json::from_str(&out_list).unwrap();
    let profiles = v_list["profiles"].as_array().unwrap();
    assert!(profiles.iter().any(|p| p["id"] == "valorant-competitive"));
    assert!(profiles.iter().any(|p| p["id"] == "cs2-max-fps"));

    let (ok_act, out_act, err_act) = run_bin(&[
        "--mock",
        "--json",
        "profiles",
        "activate",
        "valorant-competitive",
    ]);
    assert!(ok_act, "profiles activate failed: {err_act}");
    let v_act: Value = serde_json::from_str(&out_act).unwrap();
    assert_eq!(v_act["profileId"], "valorant-competitive");
    assert_eq!(v_act["thermalApplied"], true);
    assert_eq!(v_act["tccApplied"], true);
    assert_eq!(v_act["cpuBoostApplied"], true);
}

#[test]
fn cli_binary_diagnostics_export_file_and_stdout_are_sanitized() {
    let dir = tempdir().expect("tempdir");
    let out_path = dir.path().join("g-command-diag.json");
    let out_str = out_path.to_str().unwrap();

    let (ok, stdout, stderr) = run_bin(&["--mock", "diagnostics", "--out", out_str]);
    assert!(ok, "diagnostics --out failed: {stderr}");
    assert!(out_path.exists());

    let summary: Value = serde_json::from_str(&stdout).expect("summary json");
    assert_eq!(summary["sanitized"], true);

    let raw_json = fs::read_to_string(&out_path).expect("read exported diagnostics");
    let report: DiagnosticReport =
        serde_json::from_str(&raw_json).expect("deserialize DiagnosticReport");

    assert!(report.sanitized);
    assert_eq!(report.capabilities.device_model, "Dell G15 5530");
    assert_eq!(report.capabilities.bios_version, "1.18.0");
    assert_eq!(
        report.capabilities.thermal.table_kind,
        ThermalTableKind::Ustt
    );
    assert_eq!(report.capabilities.rgb.vid, Some(0x187C));
    assert_eq!(report.capabilities.rgb.pid, Some(0x0551));
    assert!(report.capabilities.gpu.nvapi_available);
    assert!(report.capabilities.gpu.limits.voltage_locked);

    // Ensure current username / hostname (if set & >= 3 chars) never appear in exported report
    for env_key in ["USER", "USERNAME", "HOSTNAME", "COMPUTERNAME"] {
        if let Ok(secret) = std::env::var(env_key) {
            let trimmed = secret.trim();
            if trimmed.len() >= 3 && !trimmed.eq_ignore_ascii_case("linux") {
                assert!(
                    !raw_json.contains(trimmed),
                    "exported diagnostics leaked env {env_key}='{trimmed}'"
                );
            }
        }
    }

    // Stdout mode without --out also produces valid DiagnosticReport JSON
    let (ok_std, out_std, err_std) = run_bin(&["--mock", "diagnostics"]);
    assert!(ok_std, "diagnostics stdout failed: {err_std}");
    let stdout_report: DiagnosticReport =
        serde_json::from_str(&out_std).expect("deserialize stdout DiagnosticReport");
    assert!(stdout_report.sanitized);
}

#[test]
fn stateful_in_process_cli_mutates_mock_backend_consistently() {
    let mock = MockHardwareSuite::new();

    // 1. Toggle G-Mode ON then OFF
    let cli_on = Cli::try_parse_from(["gcommand-cli", "--mock", "gmode", "on"]).unwrap();
    run_cli(&cli_on, &mock, &[]).unwrap();
    assert!(mock.read_telemetry().unwrap().g_mode_active);

    let cli_toggle = Cli::try_parse_from(["gcommand-cli", "--mock", "gmode", "toggle"]).unwrap();
    run_cli(&cli_toggle, &mock, &[]).unwrap();
    assert!(!mock.read_telemetry().unwrap().g_mode_active);

    // 2. OC set without --confirm leaves clocks at 0 / 0
    let cli_oc_warn = Cli::try_parse_from([
        "gcommand-cli",
        "--mock",
        "oc",
        "set",
        "--core",
        "120",
        "--mem",
        "300",
    ])
    .unwrap();
    let warn_out = run_cli(&cli_oc_warn, &mock, &[]).unwrap();
    assert!(warn_out.contains("WARNING"));
    let metrics_before = mock.read_gpu_metrics(true, true).unwrap();
    assert_eq!(metrics_before.core_offset_mhz, 0);
    assert_eq!(metrics_before.mem_offset_mhz, 0);

    // 3. OC set with --confirm applies clamped values, then oc reset restores 0 / 0
    let cli_oc_apply = Cli::try_parse_from([
        "gcommand-cli",
        "--mock",
        "oc",
        "set",
        "--core",
        "500",
        "--mem",
        "900",
        "--confirm",
    ])
    .unwrap();
    run_cli(&cli_oc_apply, &mock, &[]).unwrap();
    let metrics_after = mock.read_gpu_metrics(true, true).unwrap();
    assert_eq!(metrics_after.core_offset_mhz, 200);
    assert_eq!(metrics_after.mem_offset_mhz, 600);

    let cli_oc_reset = Cli::try_parse_from(["gcommand-cli", "--mock", "oc", "reset"]).unwrap();
    run_cli(&cli_oc_reset, &mock, &[]).unwrap();
    let metrics_reset = mock.read_gpu_metrics(true, true).unwrap();
    assert_eq!(metrics_reset.core_offset_mhz, 0);
    assert_eq!(metrics_reset.mem_offset_mhz, 0);

    // 4. TCC offset, CPU boost, and RGB static
    let cli_tcc = Cli::try_parse_from(["gcommand-cli", "--mock", "tcc", "12"]).unwrap();
    run_cli(&cli_tcc, &mock, &[]).unwrap();
    assert_eq!(mock.get_tcc_config().unwrap().current_offset_c, 12);

    let cli_boost = Cli::try_parse_from(["gcommand-cli", "--mock", "boost", "disabled"]).unwrap();
    run_cli(&cli_boost, &mock, &[]).unwrap();
    assert_eq!(mock.get_cpu_boost_mode().unwrap(), PowerBoostMode::Disabled);

    let cli_rgb = Cli::try_parse_from([
        "gcommand-cli",
        "--mock",
        "rgb",
        "static",
        "#FF00AA",
        "--zone",
        "all",
        "--brightness",
        "70",
    ])
    .unwrap();
    run_cli(&cli_rgb, &mock, &[]).unwrap();
    assert_eq!(
        mock.last_rgb_frame().unwrap(),
        vec![RgbColor::new(255, 0, 170); 4]
    );

    // 5. Profile activation switches thermal mode to GMode
    let cli_prof = Cli::try_parse_from([
        "gcommand-cli",
        "--mock",
        "profiles",
        "activate",
        "cs2-max-fps",
    ])
    .unwrap();
    run_cli(&cli_prof, &mock, &[]).unwrap();
    assert_eq!(
        mock.read_telemetry().unwrap().active_mode,
        ThermalMode::GMode
    );
}
