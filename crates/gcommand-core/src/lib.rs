//! Core domain types, hardware abstraction traits, safety guardrails, configuration
//! persistence, and mock hardware simulation for **G-Command**.

pub mod config;
pub mod error;
pub mod mock;
pub mod safety;
pub mod traits;
pub mod types;

pub use config::{
    default_config_dir, default_config_path, default_profiles, default_zone_config_for_model,
    sanitize_config, ConfigStore, CURRENT_CONFIG_SCHEMA_VERSION,
};
pub use error::{CoreError, CoreResult, ErrorPayload, GCommandError};
pub use mock::MockHardwareSuite;
pub use safety::{
    clamp_fan_boost, clamp_gpu_oc, clamp_rgb_brightness, clamp_rgb_speed, clamp_tcc_offset,
    effective_gpu_limits, sanitize_wmi_temp_c, DirtyLockPayload, DirtyShutdownLock,
    OcConfirmationManager, OcPollResult, ThermalGuard, ThermalGuardAction, AWCC_PROCESS_NAMES,
    AWCC_SERVICE_NAMES, FAN_BOOST_MAX_PERCENT, FAN_BOOST_MIN_PERCENT, GPU_CORE_OFFSET_MAX_MHZ,
    GPU_CORE_OFFSET_MIN_MHZ, GPU_MEM_OFFSET_MAX_MHZ, GPU_MEM_OFFSET_MIN_MHZ,
    OC_CONFIRM_TIMEOUT_SECS, RGB_BRIGHTNESS_MAX, RGB_BRIGHTNESS_MIN, RGB_SPEED_MAX, RGB_SPEED_MIN,
    TCC_OFFSET_MAX_C, TCC_OFFSET_MIN_C, THERMAL_GUARD_DEFAULT_CPU_C,
    THERMAL_GUARD_DEFAULT_DURATION_SECS, THERMAL_GUARD_DEFAULT_GPU_C, WMI_ARGR_ERROR_MINUS_ONE,
    WMI_ARGR_ERROR_MINUS_TWO, WMI_SENSOR_TEMP_MAX_VALID_C, WMI_SENSOR_TEMP_MIN_VALID_C,
    WMI_WRITE_COOLDOWN_MS,
};
pub use traits::{
    GameWatcher, HardwareBackend, OverclockController, RgbController, ThermalController,
};
pub use types::{
    current_timestamp_ms, default_bios_unlock_instructions, AppConfig, AppSettings, AppStatus,
    AwccConflictReport, AwccServiceStatus, BiosOcReport, BiosOcStatus, DiagnosticReport, FanInfo,
    FanRole, GameProfile, GpuCapabilities, GpuMetrics, GpuOcConfig, GpuOcLimits, GpuOcTarget,
    HardwareCapabilities, MemoryOcStatus, OcPendingState, PowerBoostMode, PowerPlanPreset,
    RgbColor, RgbDeviceCapabilities, RgbEffect, RgbHardwareKind, RgbState, RgbZoneConfig,
    SafetyAlert, SafetyAlertKind, TccConfig, TelemetrySnapshot, ThermalCapabilities, ThermalMode,
    ThermalSensorInfo, ThermalTableKind, ThermalTelemetry,
};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use tempfile::tempdir;

    use super::*;

    // --- 1. Serde camelCase Round-Trips & Protocol Mapping Tests ---

    #[test]
    fn thermal_mode_wmi_table_mappings_match_hardware_spec() {
        // Special modes (table-independent)
        assert_eq!(
            ThermalMode::Custom.to_wmi_code(ThermalTableKind::Ustt),
            Some(0x00)
        );
        assert_eq!(
            ThermalMode::Custom.to_wmi_code(ThermalTableKind::Legacy),
            Some(0x00)
        );
        assert_eq!(
            ThermalMode::GMode.to_wmi_code(ThermalTableKind::Ustt),
            Some(0xAB)
        );
        assert_eq!(
            ThermalMode::GMode.to_wmi_code(ThermalTableKind::Legacy),
            Some(0xAB)
        );

        // USTT table (0xA0..=0xA5)
        let ustt_cases = [
            (ThermalMode::Balanced, 0xA0),
            (ThermalMode::BalancedPerformance, 0xA1),
            (ThermalMode::Cool, 0xA2),
            (ThermalMode::Quiet, 0xA3),
            (ThermalMode::FullSpeed, 0xA4),
            (ThermalMode::BatterySaver, 0xA5),
        ];
        for (mode, code) in ustt_cases {
            assert_eq!(mode.to_wmi_code(ThermalTableKind::Ustt), Some(code));
            assert_eq!(
                ThermalMode::from_wmi_code(code),
                Some((mode, Some(ThermalTableKind::Ustt)))
            );
        }

        // Legacy table (0x96..=0x99)
        let legacy_cases = [
            (ThermalMode::Quiet, 0x96),
            (ThermalMode::Balanced, 0x97),
            (ThermalMode::BalancedPerformance, 0x98),
            (ThermalMode::FullSpeed, 0x99),
        ];
        for (mode, code) in legacy_cases {
            assert_eq!(mode.to_wmi_code(ThermalTableKind::Legacy), Some(code));
            assert_eq!(
                ThermalMode::from_wmi_code(code),
                Some((mode, Some(ThermalTableKind::Legacy)))
            );
        }

        // Modes absent from Legacy table return None
        assert_eq!(
            ThermalMode::Cool.to_wmi_code(ThermalTableKind::Legacy),
            None
        );
        assert_eq!(
            ThermalMode::BatterySaver.to_wmi_code(ThermalTableKind::Legacy),
            None
        );
        assert_eq!(ThermalMode::from_wmi_code(0xFF), None);
    }

    #[test]
    fn serde_camelcase_roundtrip_for_ipc_types() {
        let suite = MockHardwareSuite::new();
        let caps = suite.probe_hardware().expect("probe hardware");
        let snap = suite
            .read_snapshot(
                Some("valorant-competitive".to_string()),
                Some("VALORANT-Win64-Shipping.exe".to_string()),
            )
            .expect("read snapshot");

        let snap_json = serde_json::to_string(&snap).expect("serialize snapshot");
        assert!(snap_json.contains("\"timestampMs\""));
        assert!(snap_json.contains("\"cpuTempC\""));
        assert!(snap_json.contains("\"gpuTempC\""));
        assert!(snap_json.contains("\"gModeActive\""));
        assert!(snap_json.contains("\"fullSpeedActive\""));
        assert!(snap_json.contains("\"activeProfileId\""));
        assert!(snap_json.contains("\"detectedGame\""));
        let snap_rt: TelemetrySnapshot =
            serde_json::from_str(&snap_json).expect("deserialize snapshot");
        assert_eq!(snap, snap_rt);

        let rgb_state = RgbState {
            enabled: true,
            brightness: 75,
            effect: RgbEffect::TempReactive {
                low: RgbColor::CYAN,
                mid: RgbColor::AMBER,
                high: RgbColor::RED,
            },
            zone_config: RgbZoneConfig::g15_default(),
        };
        let rgb_json = serde_json::to_string(&rgb_state).expect("serialize rgb");
        assert!(rgb_json.contains("\"type\":\"tempReactive\""));
        assert!(rgb_json.contains("\"zoneConfig\""));
        assert!(rgb_json.contains("\"zoneIds\":[8,9,10,11]"));
        let rgb_rt: RgbState = serde_json::from_str(&rgb_json).expect("deserialize rgb");
        assert_eq!(rgb_state, rgb_rt);

        let diag = DiagnosticReport {
            schema_version: 1,
            app_version: "0.1.0".to_string(),
            generated_at_ms: 1_700_000_000_000,
            os_info: "Windows 11 x64".to_string(),
            capabilities: caps.clone(),
            telemetry: snap,
            rgb_state: rgb_rt,
            active_power_plan: PowerPlanPreset::UltimatePerformance,
            active_cpu_boost: PowerBoostMode::Aggressive,
            notes: vec!["sanitized".to_string()],
            sanitized: true,
        };
        let diag_json = serde_json::to_string(&diag).expect("serialize diag");
        assert!(diag_json.contains("\"schemaVersion\":1"));
        assert!(diag_json.contains("\"activePowerPlan\":\"ultimatePerformance\""));
        assert!(diag_json.contains("\"activeCpuBoost\":\"aggressive\""));
        let diag_rt: DiagnosticReport = serde_json::from_str(&diag_json).expect("deserialize diag");
        assert_eq!(diag, diag_rt);

        let status = AppStatus {
            version: "0.1.0".to_string(),
            is_mock: true,
            elevated_admin: true,
            vanguard_safe: true,
            dirty_shutdown_recovered: false,
            active_profile_id: Some("balanced-daily".to_string()),
            detected_game: None,
            pending_oc: Some(OcPendingState {
                pending: true,
                target: GpuOcConfig {
                    core_offset_mhz: 100,
                    mem_offset_mhz: 250,
                },
                previous: GpuOcConfig::stock(),
                remaining_secs: 12,
                timeout_secs: 15,
            }),
            active_alerts: vec![SafetyAlert {
                kind: SafetyAlertKind::AwccConflict,
                message: "AWCCService running".to_string(),
                timestamp_ms: 12345,
            }],
            capabilities: caps,
        };
        let status_json = serde_json::to_string(&status).expect("serialize status");
        assert!(status_json.contains("\"vanguardSafe\":true"));
        assert!(status_json.contains("\"dirtyShutdownRecovered\":false"));
        assert!(status_json.contains("\"awccConflict\""));
        let status_rt: AppStatus = serde_json::from_str(&status_json).expect("deserialize status");
        assert_eq!(status, status_rt);

        // Verify serde aliases for ThermalMode
        assert_eq!(
            serde_json::from_str::<ThermalMode>("\"performance\"").unwrap(),
            ThermalMode::BalancedPerformance
        );
        assert_eq!(
            serde_json::from_str::<ThermalMode>("\"manual\"").unwrap(),
            ThermalMode::Custom
        );

        // Verify PowerBoostMode & PowerPlanPreset helpers
        for idx in 0..=4 {
            let mode = PowerBoostMode::from_index(idx).expect("valid boost index");
            assert_eq!(mode.to_index(), idx);
        }
        assert_eq!(PowerBoostMode::from_index(5), None);
        assert_eq!(
            PowerPlanPreset::Balanced.guid_str(),
            "381b4222-f694-41f0-9685-ff5bb260df2e"
        );
    }

    #[test]
    fn rgb_color_hex_and_lerp() {
        let cyan = RgbColor::from_hex("#00e5ff").expect("parse hex");
        assert_eq!(cyan, RgbColor::CYAN);
        assert_eq!(cyan.to_hex(), "#00E5FF");
        assert_eq!(
            RgbColor::from_hex("FF00AA").unwrap(),
            RgbColor::new(255, 0, 170)
        );
        assert!(RgbColor::from_hex("#12345").is_err());
        assert!(RgbColor::from_hex("#ZZZZZZ").is_err());

        let mid = RgbColor::new(0, 100, 200).lerp(RgbColor::new(100, 200, 100), 0.5);
        assert_eq!(mid, RgbColor::new(50, 150, 150));
    }

    // --- 2. Safety Clamps & WMI Sanitization Tests ---

    #[test]
    fn safety_clamps_enforce_hard_bounds_and_driver_intersection() {
        // Hard bounds without driver limits: core [-300, +200], mem [-500, +600]
        let clamped_high = clamp_gpu_oc(
            GpuOcConfig {
                core_offset_mhz: 999,
                mem_offset_mhz: 2500,
            },
            None,
        );
        assert_eq!(clamped_high.core_offset_mhz, 200);
        assert_eq!(clamped_high.mem_offset_mhz, 600);

        let clamped_low = clamp_gpu_oc(
            GpuOcConfig {
                core_offset_mhz: -900,
                mem_offset_mhz: -1200,
            },
            None,
        );
        assert_eq!(clamped_low.core_offset_mhz, -300);
        assert_eq!(clamped_low.mem_offset_mhz, -500);

        // Intersect with stricter driver range (core [-150, +150], mem [-400, +1000])
        let limits = effective_gpu_limits(Some((-150, 150)), Some((-400, 1000)));
        assert_eq!(limits.core_min_mhz, -150);
        assert_eq!(limits.core_max_mhz, 150);
        assert_eq!(limits.mem_min_mhz, -400);
        assert_eq!(limits.mem_max_mhz, 600); // Hard cap wins over driver +1000!
        assert!(limits.voltage_locked);

        let clamped_with_driver = clamp_gpu_oc(
            GpuOcConfig {
                core_offset_mhz: 180,
                mem_offset_mhz: -450,
            },
            Some(&limits),
        );
        assert_eq!(clamped_with_driver.core_offset_mhz, 150);
        assert_eq!(clamped_with_driver.mem_offset_mhz, -400);

        // TCC, Fan boost, RGB clamps
        assert_eq!(clamp_tcc_offset(25, None), 15);
        assert_eq!(clamp_tcc_offset(12, Some(10)), 10);
        assert_eq!(clamp_tcc_offset(12, Some(20)), 12);
        assert_eq!(clamp_tcc_offset(18, Some(20)), 15);
        assert_eq!(clamp_fan_boost(150), 100);
        assert_eq!(clamp_fan_boost(42), 42);
        assert_eq!(clamp_rgb_brightness(120), 100);
        assert_eq!(clamp_rgb_speed(0), 1);
        assert_eq!(clamp_rgb_speed(99), 10);

        // WMI temperature quirk filtering
        assert_eq!(sanitize_wmi_temp_c(0), None);
        assert_eq!(sanitize_wmi_temp_c(151), None);
        assert_eq!(sanitize_wmi_temp_c(5000), None);
        assert_eq!(sanitize_wmi_temp_c(0xFFFF_FFFF), None);
        assert_eq!(sanitize_wmi_temp_c(0xFFFF_FFFE), None);
        assert_eq!(sanitize_wmi_temp_c(72), Some(72.0));
        assert_eq!(sanitize_wmi_temp_c(150), Some(150.0));
    }

    // --- 3. Thermal Auto-Revert Guard Tests ---

    #[test]
    fn thermal_guard_triggers_only_after_sustained_excursion_with_oc() {
        let mut guard = ThermalGuard::new(87, 98, 10);
        let t0 = Instant::now();

        // Ignored when OC is not active
        assert_eq!(
            guard.evaluate_at(t0, Some(99.0), Some(90.0), false),
            ThermalGuardAction::Normal
        );

        // Excursion begins at t0
        assert!(matches!(
            guard.evaluate_at(t0, Some(80.0), Some(88.0), true),
            ThermalGuardAction::Elevated {
                elapsed_secs: 0,
                ..
            }
        ));

        // Still elevated at +9s
        assert!(matches!(
            guard.evaluate_at(t0 + Duration::from_secs(9), Some(80.0), Some(89.0), true),
            ThermalGuardAction::Elevated {
                elapsed_secs: 9,
                ..
            }
        ));
        assert!(!guard.is_triggered());

        // Triggers emergency revert at +10s
        assert!(matches!(
            guard.evaluate_at(t0 + Duration::from_secs(10), Some(80.0), Some(87.0), true),
            ThermalGuardAction::EmergencyRevert { .. }
        ));
        assert!(guard.is_triggered());

        // Resets once cooled down
        assert_eq!(
            guard.evaluate_at(t0 + Duration::from_secs(12), Some(70.0), Some(72.0), true),
            ThermalGuardAction::Normal
        );
        assert!(!guard.is_triggered());
    }

    // --- 4. 15-Second OC Confirmation State Machine Tests ---

    #[test]
    fn oc_confirmation_timer_rolls_back_after_15s_and_locks_on_confirm() {
        let mut mgr = OcConfirmationManager::default();
        let t0 = Instant::now();

        assert_eq!(mgr.poll_at(t0), OcPollResult::Idle);

        // Start preview of +100/+250 MHz (clamped)
        let pending = mgr.begin_preview_at(
            t0,
            GpuOcConfig {
                core_offset_mhz: 100,
                mem_offset_mhz: 250,
            },
        );
        assert!(pending.pending);
        assert_eq!(pending.remaining_secs, 15);
        assert_eq!(pending.previous, GpuOcConfig::stock());

        // Still pending at +10s (5s left)
        assert_eq!(
            mgr.poll_at(t0 + Duration::from_secs(10)),
            OcPollResult::Pending { remaining_secs: 5 }
        );

        // Expires at +15s -> reverts to stock
        assert_eq!(
            mgr.poll_at(t0 + Duration::from_secs(15)),
            OcPollResult::TimedOutRevert {
                revert_to: GpuOcConfig::stock(),
                expired_target: GpuOcConfig {
                    core_offset_mhz: 100,
                    mem_offset_mhz: 250,
                },
            }
        );
        assert_eq!(mgr.confirmed(), GpuOcConfig::stock());
        assert!(mgr.confirm_at(t0 + Duration::from_secs(16)).is_err());

        // Second preview confirmed at +3s -> locks in +75/+150
        let t1 = t0 + Duration::from_secs(20);
        mgr.begin_preview_at(
            t1,
            GpuOcConfig {
                core_offset_mhz: 75,
                mem_offset_mhz: 150,
            },
        );
        let locked = mgr
            .confirm_at(t1 + Duration::from_secs(3))
            .expect("confirm within 15s");
        assert_eq!(locked.core_offset_mhz, 75);
        assert_eq!(locked.mem_offset_mhz, 150);
        assert_eq!(mgr.confirmed(), locked);

        // Subsequent unconfirmed preview rolls back to +75/+150 (last confirmed baseline)
        let t2 = t1 + Duration::from_secs(10);
        mgr.begin_preview_at(
            t2,
            GpuOcConfig {
                core_offset_mhz: 250, // clamps to +200
                mem_offset_mhz: 900,  // clamps to +600
            },
        );
        let expired = mgr.poll_at(t2 + Duration::from_secs(15));
        assert_eq!(
            expired,
            OcPollResult::TimedOutRevert {
                revert_to: locked,
                expired_target: GpuOcConfig {
                    core_offset_mhz: 200,
                    mem_offset_mhz: 600,
                },
            }
        );

        // Reset to stock bypasses timer immediately
        let stock_state = mgr.begin_preview_at(t2 + Duration::from_secs(20), GpuOcConfig::stock());
        assert!(!stock_state.pending);
        assert_eq!(mgr.confirmed(), GpuOcConfig::stock());
    }

    // --- 5. Dirty-Shutdown Lockfile Recovery Tests ---

    #[test]
    fn dirty_shutdown_lock_acquires_detects_recovers_and_releases() {
        let dir = tempdir().expect("tempdir");
        let lock = DirtyShutdownLock::new(dir.path().join("oc_active.lock"));

        // Clean startup -> None
        assert!(!lock.is_locked());
        assert_eq!(lock.check_and_clear_on_startup().unwrap(), None);

        // Acquire for non-zero OC
        lock.acquire(GpuOcConfig {
            core_offset_mhz: 110,
            mem_offset_mhz: 300,
        })
        .expect("acquire lock");
        assert!(lock.is_locked());

        // Simulated crash recovery on next boot
        let recovered = lock
            .check_and_clear_on_startup()
            .expect("startup check")
            .expect("dirty lock detected");
        assert_eq!(recovered.core_offset_mhz, 110);
        assert_eq!(recovered.mem_offset_mhz, 300);
        assert!(!lock.is_locked());

        // Stock OC releases lock instead of leaving a file
        lock.acquire(GpuOcConfig {
            core_offset_mhz: 50,
            mem_offset_mhz: 0,
        })
        .unwrap();
        assert!(lock.is_locked());
        lock.acquire(GpuOcConfig::stock()).unwrap();
        assert!(!lock.is_locked());

        // Corrupt lockfile still triggers dirty-shutdown recovery cleanly
        fs::write(lock.path(), b"{corrupt json").unwrap();
        assert!(lock.check_and_clear_on_startup().unwrap().is_some());
        assert!(!lock.is_locked());
    }

    // --- 6. Config Persistence, Sanitization & DMI Zone Heuristic Tests ---

    #[test]
    fn config_persistence_defaults_sanitization_and_dmi_heuristics() {
        let dir = tempdir().expect("tempdir");
        let store = ConfigStore::new(dir.path().join("nested").join("config.json"));

        // Missing file loads defaults with Valorant Competitive & CS2 Max FPS
        let mut cfg = store.load().expect("load defaults");
        assert_eq!(cfg.schema_version, CURRENT_CONFIG_SCHEMA_VERSION);
        assert!(cfg.profiles.iter().any(|p| p.id == "valorant-competitive"
            && p.executables
                .contains(&"VALORANT-Win64-Shipping.exe".to_string())));
        assert!(cfg
            .profiles
            .iter()
            .any(|p| p.id == "cs2-max-fps" && p.executables.contains(&"cs2.exe".to_string())));
        assert!(!cfg.settings.apply_oc_on_startup);
        assert!(cfg.settings.destroy_webview_on_tray);

        // Attempt unsafe values -> save & reload must sanitize them
        cfg.saved_gpu_oc = GpuOcConfig {
            core_offset_mhz: 500,
            mem_offset_mhz: 1200,
        };
        cfg.default_tcc_offset_c = 40;
        cfg.settings.apply_oc_on_startup = true; // Must be forced false since oc_stability_verified == false
        cfg.rgb.brightness = 250;

        // Add custom profile & ensure built-in cannot be deleted
        let custom = GameProfile {
            id: "apex-custom".to_string(),
            name: "Apex Legends".to_string(),
            description: "Custom profile".to_string(),
            builtin: true, // forced false on insert
            enabled: true,
            executables: vec!["r5apex.exe".to_string()],
            thermal_mode: ThermalMode::GMode,
            g_mode: true,
            full_speed_fans: false,
            tcc_offset_c: Some(20),
            power_plan: PowerPlanPreset::HighPerformance,
            cpu_boost_mode: PowerBoostMode::Aggressive,
            gpu_oc: GpuOcConfig {
                core_offset_mhz: 400,
                mem_offset_mhz: 900,
            },
            apply_gpu_oc: true,
            rgb_override: None,
        };
        ConfigStore::upsert_profile(&mut cfg, custom).unwrap();
        assert!(ConfigStore::delete_profile(&mut cfg, "valorant-competitive").is_err());

        store.save(&cfg).expect("atomic save");
        let reloaded = store.load().expect("reload");

        assert_eq!(reloaded.saved_gpu_oc.core_offset_mhz, 200);
        assert_eq!(reloaded.saved_gpu_oc.mem_offset_mhz, 600);
        assert_eq!(reloaded.default_tcc_offset_c, 15);
        assert!(!reloaded.settings.apply_oc_on_startup);
        assert_eq!(reloaded.rgb.brightness, 100);

        let apex = reloaded
            .profiles
            .iter()
            .find(|p| p.id == "apex-custom")
            .expect("custom profile persisted");
        assert!(!apex.builtin);
        assert_eq!(apex.tcc_offset_c, Some(15));
        assert_eq!(apex.gpu_oc.core_offset_mhz, 200);
        assert_eq!(apex.gpu_oc.mem_offset_mhz, 600);

        let mut mutable = reloaded;
        ConfigStore::delete_profile(&mut mutable, "apex-custom").expect("delete custom profile");
        assert!(!mutable.profiles.iter().any(|p| p.id == "apex-custom"));

        // DMI model zone heuristics (HARDWARE_SPEC.md §2.1)
        assert_eq!(
            default_zone_config_for_model("Dell G15 5530").zone_ids,
            [8, 9, 10, 11]
        );
        assert_eq!(
            default_zone_config_for_model("Dell G15 5515").zone_ids,
            [8, 9, 10, 11]
        );
        assert_eq!(
            default_zone_config_for_model("Dell G5 5500").zone_ids,
            [0, 1, 2, 3]
        );
        assert_eq!(
            default_zone_config_for_model("Dell G7 7590").zone_ids,
            [0, 1, 2, 3]
        );
    }

    // --- 7. MockHardwareSuite Comprehensive Behavioral Tests ---

    #[test]
    fn mock_hardware_suite_simulates_g15_5530_rtx4060_realistically() {
        let mock = MockHardwareSuite::new();

        // Capabilities match Dell G15 5530 + RTX 4060 + PID 0x0551
        let caps = mock.probe_hardware().unwrap();
        assert!(caps.is_mock);
        assert_eq!(caps.device_model, "Dell G15 5530");
        assert_eq!(caps.thermal.table_kind, ThermalTableKind::Ustt);
        assert!(caps.thermal.supports_g_mode);
        assert!(caps.thermal.supports_tcc_offset);
        assert_eq!(caps.rgb.hardware_kind, RgbHardwareKind::AlienFxV4);
        assert_eq!(caps.rgb.vid, Some(0x187C));
        assert_eq!(caps.rgb.pid, Some(0x0551));
        assert!(caps.rgb.skip_wait_for_busy);
        assert_eq!(caps.rgb.default_zone_ids, [8, 9, 10, 11]);
        assert_eq!(
            caps.gpu.gpu_name.as_deref(),
            Some("NVIDIA GeForce RTX 4060 Laptop GPU")
        );
        assert!(!caps.awcc_conflicts.has_conflict);

        // Baseline Balanced telemetry
        let balanced_snap = mock.read_snapshot(None, None).unwrap();
        assert_eq!(balanced_snap.active_mode, ThermalMode::Balanced);
        assert!(!balanced_snap.g_mode_active);
        assert!(balanced_snap.gpu_temp_c.is_some()); // Provided via NVAPI even though WMI sensor 0x06 is None!

        // G-Mode raises fans & clocks
        mock.set_g_mode(true).unwrap();
        let gmode_snap = mock.read_snapshot(None, None).unwrap();
        assert!(gmode_snap.g_mode_active);
        assert_eq!(gmode_snap.active_mode, ThermalMode::GMode);
        assert!(gmode_snap.cpu_fan_rpm.unwrap() > balanced_snap.cpu_fan_rpm.unwrap());
        assert!(gmode_snap.gpu_core_clock_mhz.unwrap() > balanced_snap.gpu_core_clock_mhz.unwrap());

        // Exiting G-Mode restores Balanced
        mock.set_g_mode(false).unwrap();
        let after_gmode = mock.read_snapshot(None, None).unwrap();
        assert!(!after_gmode.g_mode_active);
        assert_eq!(after_gmode.active_mode, ThermalMode::Balanced);

        // Full Speed cools lower than Quiet
        mock.set_full_speed(true).unwrap();
        let full_snap = mock.read_snapshot(None, None).unwrap();
        assert!(full_snap.full_speed_active);
        mock.set_thermal_mode(ThermalMode::Quiet).unwrap();
        let quiet_snap = mock.read_snapshot(None, None).unwrap();
        assert!(full_snap.cpu_fan_rpm.unwrap() > quiet_snap.cpu_fan_rpm.unwrap());

        // TCC Offset caps simulated CPU temperature
        mock.set_thermal_mode(ThermalMode::BalancedPerformance)
            .unwrap();
        mock.set_tcc_offset(15).unwrap(); // 85°C cap (clamped <= 15)
        let tcc = mock.get_tcc_config().unwrap();
        assert_eq!(tcc.current_offset_c, 15);
        assert_eq!(tcc.effective_limit_c(), 85);

        // GPU OC clamping & clock increase
        let applied = mock
            .apply_gpu_oc(GpuOcConfig {
                core_offset_mhz: 250, // clamped to +200
                mem_offset_mhz: 800,  // clamped to +600
            })
            .unwrap();
        assert_eq!(applied.core_offset_mhz, 200);
        assert_eq!(applied.mem_offset_mhz, 600);
        let oc_snap = mock.read_snapshot(None, None).unwrap();
        assert_eq!(oc_snap.gpu_core_offset_mhz, 200);
        assert_eq!(oc_snap.gpu_mem_offset_mhz, 600);

        // Optimus D3cold battery guard when on DC with no game active
        mock.set_ac_power(false).unwrap();
        let battery_snap = mock.read_snapshot(None, None).unwrap();
        assert!(battery_snap.dgpu_sleeping);
        assert_eq!(battery_snap.gpu_temp_c, None);
        mock.set_ac_power(true).unwrap();

        // RGB 4-zone & zone probe
        let zones = RgbZoneConfig::g15_default();
        mock.apply_frame(&[RgbColor::RED], 85, &zones).unwrap();
        assert_eq!(mock.last_rgb_frame().unwrap(), vec![RgbColor::RED; 4]);
        mock.probe_zone(9, RgbColor::GREEN).unwrap();
        assert_eq!(mock.last_probed_zone().unwrap(), Some((9, RgbColor::GREEN)));
        mock.turn_off(&zones).unwrap();
        assert!(!mock.current_rgb_state().unwrap().enabled);

        // BIOS OC status & AWCC conflict simulation
        mock.set_bios_oc_status(BiosOcStatus::LockedInBios).unwrap();
        assert_eq!(
            mock.get_bios_oc_report().unwrap().status,
            BiosOcStatus::LockedInBios
        );
        mock.set_awcc_conflict(true).unwrap();
        let conflict = mock.detect_awcc_conflicts();
        assert!(conflict.has_conflict);
        assert!(conflict
            .running_services
            .contains(&"AWCCService".to_string()));

        // GameWatcher matching (case-insensitive)
        let profiles = default_profiles();
        mock.set_running_processes(vec![
            "explorer.exe".to_string(),
            "valorant-win64-shipping.exe".to_string(),
        ])
        .unwrap();
        let (matched_profile, exe) = mock
            .find_matching_profile(&profiles)
            .unwrap()
            .expect("matched Valorant profile");
        assert_eq!(matched_profile.id, "valorant-competitive");
        assert_eq!(exe, "valorant-win64-shipping.exe");

        // Emergency safe reset clears GPU OC & restores Balanced
        mock.set_g_mode(true).unwrap();
        mock.emergency_safe_reset().unwrap();
        let reset_snap = mock.read_snapshot(None, None).unwrap();
        assert_eq!(reset_snap.gpu_core_offset_mhz, 0);
        assert_eq!(reset_snap.gpu_mem_offset_mhz, 0);
        assert!(!reset_snap.g_mode_active);
        assert_eq!(reset_snap.active_mode, ThermalMode::Balanced);
    }
}
