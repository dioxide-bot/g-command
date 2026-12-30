//! Anti-cheat-safe game process watcher and automatic profile orchestrator for **G-Command**.
//!
//! # Anti-Cheat Guarantee
//! Process detection uses strictly read-only Win32 `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)`
//! with `Process32FirstW` / `Process32NextW`. Zero game handles are opened, zero memory is read,
//! and zero hooks or kernel drivers are used (100% compatible with Riot Vanguard and VAC).

pub mod engine;
pub mod presets;
pub mod watcher;

pub use engine::{
    apply_profile_to_backend, capture_baseline, resolve_highest_priority_match,
    restore_baseline_to_backend, BaselineSnapshot, EnginePhase, ProfileApplyReport, ProfileEngine,
    ProfileEngineConfig, ProfileTransition, DEFAULT_EXIT_DEBOUNCE_SECS,
    DEFAULT_LAUNCH_DEBOUNCE_SECS,
};
pub use gcommand_core;
pub use presets::{
    balanced_profile, builtin_profiles, cs2_profile, find_builtin_profile, max_cooling_profile,
    quiet_battery_profile, valorant_profile, PROFILE_ID_BALANCED, PROFILE_ID_CS2,
    PROFILE_ID_MAX_COOLING, PROFILE_ID_QUIET_BATTERY, PROFILE_ID_VALORANT,
};
pub use watcher::{
    decode_utf16_exe_name, exe_names_match, match_all_profiles, normalize_exe_basename,
    MockProcessProvider, ProcessSnapshotProvider, ToolhelpGameWatcher, ToolhelpProcessProvider,
};

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use gcommand_core::{
        AwccConflictReport, BiosOcReport, CoreError, CoreResult, GameProfile, GameWatcher,
        GpuCapabilities, GpuMetrics, GpuOcConfig, HardwareBackend, MemoryOcStatus,
        MockHardwareSuite, OverclockController, PowerBoostMode, PowerPlanPreset, RgbColor,
        RgbController, RgbDeviceCapabilities, RgbEffect, RgbState, RgbZoneConfig, TccConfig,
        ThermalCapabilities, ThermalController, ThermalMode, ThermalTelemetry,
    };

    use super::*;

    fn valorant_with_oc_and_red_rgb() -> GameProfile {
        let mut profile = valorant_profile();
        profile.apply_gpu_oc = true;
        profile.gpu_oc = GpuOcConfig {
            core_offset_mhz: 75,
            mem_offset_mhz: 150,
        };
        profile.rgb_override = Some(RgbState {
            enabled: true,
            brightness: 95,
            effect: RgbEffect::Static {
                zones: vec![RgbColor::RED; 4],
            },
            zone_config: RgbZoneConfig::g15_default(),
        });
        profile
    }

    fn cs2_with_oc() -> GameProfile {
        let mut profile = cs2_profile();
        profile.apply_gpu_oc = true;
        profile.gpu_oc = GpuOcConfig {
            core_offset_mhz: 100,
            mem_offset_mhz: 250,
        };
        profile
    }

    // --- 1. Watcher & UTF-16 Decoding Tests ---

    #[test]
    fn watcher_case_insensitive_matching_and_utf16_decoding() {
        // UTF-16 null-terminated decoding (mirrors PROCESSENTRY32W.szExeFile)
        let mut raw = [0u16; 260];
        for (i, ch) in "VALORANT-Win64-Shipping.exe".encode_utf16().enumerate() {
            raw[i] = ch;
        }
        assert_eq!(
            decode_utf16_exe_name(&raw).as_deref(),
            Some("VALORANT-Win64-Shipping.exe")
        );

        // Path normalization inside UTF-16 buffer
        let path_utf16: Vec<u16> = r"C:\Games\Counter-Strike 2\bin\win64\cs2.exe\0"
            .replace(r"\0", "\0")
            .encode_utf16()
            .collect();
        assert_eq!(
            decode_utf16_exe_name(&path_utf16).as_deref(),
            Some("cs2.exe")
        );
        assert_eq!(decode_utf16_exe_name(&[0u16; 16]), None);

        // Production watcher compiles and returns empty list on non-Windows
        #[cfg(not(windows))]
        {
            let prod = ToolhelpGameWatcher::new();
            assert!(prod.running_process_names().unwrap().is_empty());
        }

        // MockProcessProvider case-insensitive matching & disabled profile skipping
        let provider = MockProcessProvider::with_processes([
            "explorer.exe",
            "valorant-win64-shipping.exe",
            "CS2.EXE",
        ]);
        let watcher = ToolhelpGameWatcher::with_provider(provider);

        let mut profiles = builtin_profiles();
        let all_matches = watcher.find_all_matching_profiles(&profiles).unwrap();
        assert_eq!(all_matches.len(), 2);
        assert_eq!(all_matches[0].0.id, PROFILE_ID_VALORANT);
        assert_eq!(all_matches[0].1, "valorant-win64-shipping.exe");
        assert_eq!(all_matches[1].0.id, PROFILE_ID_CS2);
        assert_eq!(all_matches[1].1, "CS2.EXE");

        // Disable Valorant -> CS2 becomes the first match
        profiles[0].enabled = false;
        let first = watcher
            .find_matching_profile(&profiles)
            .unwrap()
            .expect("CS2 should match");
        assert_eq!(first.0.id, PROFILE_ID_CS2);
        assert_eq!(first.1, "CS2.EXE");
    }

    // --- 2. Valorant Launch Debounce -> Apply -> Exit Debounce -> Clean Baseline Revert ---

    #[test]
    fn valorant_launch_debounce_applies_profile_and_exit_debounce_reverts_baseline_cleanly() {
        let backend = MockHardwareSuite::new();

        // Configure a distinct pre-game user baseline
        backend.set_thermal_mode(ThermalMode::Cool).unwrap();
        backend.set_tcc_offset(4).unwrap();
        backend.set_power_plan(PowerPlanPreset::Balanced).unwrap();
        backend
            .set_cpu_boost_mode(PowerBoostMode::EfficientEnabled)
            .unwrap();
        let baseline_rgb = RgbState {
            enabled: true,
            brightness: 65,
            effect: RgbEffect::Static {
                zones: vec![RgbColor::CYAN; 4],
            },
            zone_config: RgbZoneConfig::g15_default(),
        };
        backend.apply_state(&baseline_rgb).unwrap();

        let watcher = ToolhelpGameWatcher::with_provider(MockProcessProvider::with_processes([
            "explorer.exe",
            "RiotClientServices.exe",
        ]));
        let profiles = vec![valorant_with_oc_and_red_rgb(), cs2_with_oc()];

        let mut engine = ProfileEngine::new(ProfileEngineConfig::default())
            .with_initial_rgb(Some(baseline_rgb.clone()));
        let t0 = Instant::now();

        // Idle: only Riot Client running (not the game binary) -> NoChange
        assert_eq!(
            engine.poll_at(t0, &watcher, &profiles, &backend).unwrap(),
            ProfileTransition::NoChange
        );
        assert_eq!(engine.active_profile_id(), None);

        // t0 + 1s: VALORANT-Win64-Shipping.exe appears -> starts 3s launch debounce
        watcher
            .provider()
            .add_process("VALORANT-Win64-Shipping.exe");
        let t1 = t0 + Duration::from_secs(1);
        assert!(matches!(
            engine.poll_at(t1, &watcher, &profiles, &backend).unwrap(),
            ProfileTransition::LaunchDebouncing {
                ref profile_id,
                elapsed,
                required,
                ..
            } if profile_id == PROFILE_ID_VALORANT
                && elapsed == Duration::ZERO
                && required == Duration::from_secs(3)
        ));
        // Hardware must still be at baseline during launch debounce
        assert_eq!(
            backend.read_telemetry().unwrap().active_mode,
            ThermalMode::Cool
        );
        assert!(!backend.read_telemetry().unwrap().g_mode_active);

        // t1 + 2s: still debouncing (2s < 3s)
        let t2 = t1 + Duration::from_secs(2);
        assert!(matches!(
            engine.poll_at(t2, &watcher, &profiles, &backend).unwrap(),
            ProfileTransition::LaunchDebouncing { elapsed, .. } if elapsed == Duration::from_secs(2)
        ));
        assert!(!backend.read_telemetry().unwrap().g_mode_active);

        // t1 + 3s: launch debounce satisfied -> activates Valorant profile!
        let t3 = t1 + Duration::from_secs(3);
        let activated = engine.poll_at(t3, &watcher, &profiles, &backend).unwrap();
        match activated {
            ProfileTransition::Activated {
                profile_id,
                executable,
                report,
            } => {
                assert_eq!(profile_id, PROFILE_ID_VALORANT);
                assert_eq!(executable, "VALORANT-Win64-Shipping.exe");
                assert!(report.is_clean());
                assert!(report.thermal_applied);
                assert!(report.tcc_applied);
                assert!(report.power_plan_applied);
                assert!(report.cpu_boost_applied);
                assert!(report.gpu_oc_applied);
                assert!(report.rgb_applied);
                assert_eq!(
                    report.applied_gpu_oc,
                    Some(GpuOcConfig {
                        core_offset_mhz: 75,
                        mem_offset_mhz: 150,
                    })
                );
            }
            other => panic!("expected Activated transition, got {other:?}"),
        }

        // Verify hardware state matches Valorant profile (G-Mode + OC + Red RGB + TCC 10 + Aggressive)
        let active_snap = backend
            .read_snapshot(
                engine.active_profile_id().map(str::to_string),
                engine.detected_game().map(str::to_string),
            )
            .unwrap();
        assert!(active_snap.g_mode_active);
        assert_eq!(active_snap.active_mode, ThermalMode::GMode);
        assert_eq!(active_snap.tcc_offset_c, Some(10));
        assert_eq!(active_snap.gpu_core_offset_mhz, 75);
        assert_eq!(active_snap.gpu_mem_offset_mhz, 150);
        assert_eq!(
            backend.get_power_plan().unwrap(),
            PowerPlanPreset::UltimatePerformance
        );
        assert_eq!(
            backend.get_cpu_boost_mode().unwrap(),
            PowerBoostMode::Aggressive
        );
        assert_eq!(backend.last_rgb_frame().unwrap(), vec![RgbColor::RED; 4]);
        assert_eq!(backend.current_rgb_state().unwrap().brightness, 95);

        // Steady-state poll while still running -> NoChange
        assert_eq!(
            engine
                .poll_at(t3 + Duration::from_secs(10), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::NoChange
        );

        // Game exits -> enters 5s exit debounce
        watcher
            .provider()
            .remove_process("VALORANT-Win64-Shipping.exe");
        let t_exit = t3 + Duration::from_secs(20);
        assert!(matches!(
            engine
                .poll_at(t_exit, &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::ExitDebouncing {
                ref profile_id,
                elapsed,
                required,
            } if profile_id == PROFILE_ID_VALORANT
                && elapsed == Duration::ZERO
                && required == Duration::from_secs(5)
        ));
        // Still active on hardware during exit debounce
        assert!(backend.read_telemetry().unwrap().g_mode_active);
        assert_eq!(engine.active_profile_id(), Some(PROFILE_ID_VALORANT));
        assert_eq!(engine.detected_game(), None);

        // t_exit + 4s: still debouncing
        assert!(matches!(
            engine
                .poll_at(
                    t_exit + Duration::from_secs(4),
                    &watcher,
                    &profiles,
                    &backend
                )
                .unwrap(),
            ProfileTransition::ExitDebouncing { elapsed, .. } if elapsed == Duration::from_secs(4)
        ));
        assert!(backend.read_telemetry().unwrap().g_mode_active);

        // t_exit + 5s: exit debounce satisfied -> reverts cleanly to pre-game baseline!
        let reverted = engine
            .poll_at(
                t_exit + Duration::from_secs(5),
                &watcher,
                &profiles,
                &backend,
            )
            .unwrap();
        match reverted {
            ProfileTransition::RevertedToBaseline {
                previous_profile_id,
                report,
            } => {
                assert_eq!(previous_profile_id, PROFILE_ID_VALORANT);
                assert!(report.is_clean());
            }
            other => panic!("expected RevertedToBaseline, got {other:?}"),
        }

        // Verify EVERY baseline field was cleanly restored
        assert_eq!(engine.phase(), &EnginePhase::Idle);
        assert_eq!(engine.active_profile_id(), None);
        assert_eq!(engine.baseline(), None);

        let restored = backend.read_snapshot(None, None).unwrap();
        assert!(!restored.g_mode_active);
        assert_eq!(restored.active_mode, ThermalMode::Cool);
        assert_eq!(restored.tcc_offset_c, Some(4));
        assert_eq!(restored.gpu_core_offset_mhz, 0);
        assert_eq!(restored.gpu_mem_offset_mhz, 0);
        assert_eq!(backend.get_power_plan().unwrap(), PowerPlanPreset::Balanced);
        assert_eq!(
            backend.get_cpu_boost_mode().unwrap(),
            PowerBoostMode::EfficientEnabled
        );
        assert_eq!(backend.current_rgb_state().unwrap(), baseline_rgb);
        assert_eq!(backend.last_rgb_frame().unwrap(), vec![RgbColor::CYAN; 4]);
    }

    // --- 3. Transient Launch Cancelled Before Debounce ---

    #[test]
    fn transient_process_exiting_before_launch_debounce_never_touches_hardware() {
        let backend = MockHardwareSuite::new();
        let watcher =
            ToolhelpGameWatcher::with_provider(MockProcessProvider::with_processes(["cs2.exe"]));
        let profiles = vec![cs2_with_oc()];
        let mut engine = ProfileEngine::default();
        let t0 = Instant::now();

        assert!(matches!(
            engine.poll_at(t0, &watcher, &profiles, &backend).unwrap(),
            ProfileTransition::LaunchDebouncing { .. }
        ));

        // Process vanishes after 2s (< 3s launch debounce)
        watcher.provider().clear();
        assert_eq!(
            engine
                .poll_at(t0 + Duration::from_secs(2), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::LaunchCancelled {
                profile_id: PROFILE_ID_CS2.to_string()
            }
        );

        assert_eq!(engine.phase(), &EnginePhase::Idle);
        assert!(!backend.read_telemetry().unwrap().g_mode_active);
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_core_offset_mhz,
            0
        );
    }

    // --- 4. CS2 Quick Exit & Relaunch Within Exit Debounce Does NOT Flap ---

    #[test]
    fn cs2_exit_and_relaunch_within_exit_debounce_does_not_flap() {
        let backend = MockHardwareSuite::new();
        let watcher =
            ToolhelpGameWatcher::with_provider(MockProcessProvider::with_processes(["cs2.exe"]));
        let profiles = vec![valorant_with_oc_and_red_rgb(), cs2_with_oc()];
        let mut engine = ProfileEngine::default();
        let t0 = Instant::now();

        // Debounce and activate CS2
        assert!(matches!(
            engine.poll_at(t0, &watcher, &profiles, &backend).unwrap(),
            ProfileTransition::LaunchDebouncing { .. }
        ));
        assert!(matches!(
            engine
                .poll_at(t0 + Duration::from_secs(3), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::Activated { ref profile_id, .. } if profile_id == PROFILE_ID_CS2
        ));
        assert!(backend.read_telemetry().unwrap().g_mode_active);
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_core_offset_mhz,
            100
        );
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_mem_offset_mhz,
            250
        );

        // CS2 briefly disappears (e.g., map reload / Valve Anti-Cheat handoff)
        watcher.provider().clear();
        let t_drop = t0 + Duration::from_secs(10);
        assert!(matches!(
            engine
                .poll_at(t_drop, &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::ExitDebouncing { ref profile_id, .. } if profile_id == PROFILE_ID_CS2
        ));

        // 3 seconds later (< 5s exit debounce), cs2.exe is back!
        watcher.provider().add_process("CS2.EXE");
        let t_back = t_drop + Duration::from_secs(3);
        assert_eq!(
            engine
                .poll_at(t_back, &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::ExitCancelled {
                profile_id: PROFILE_ID_CS2.to_string()
            }
        );

        // Must remain seamlessly active without ever reverting fans or OC
        assert_eq!(engine.active_profile_id(), Some(PROFILE_ID_CS2));
        assert_eq!(engine.detected_game(), Some("CS2.EXE"));
        assert!(backend.read_telemetry().unwrap().g_mode_active);
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_core_offset_mhz,
            100
        );
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_mem_offset_mhz,
            250
        );

        // Now exit permanently -> after 5s cleanly reverts to Balanced + stock OC
        watcher.provider().clear();
        let t_final_exit = t_back + Duration::from_secs(5);
        assert!(matches!(
            engine
                .poll_at(t_final_exit, &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::ExitDebouncing { .. }
        ));
        assert!(matches!(
            engine
                .poll_at(
                    t_final_exit + Duration::from_secs(5),
                    &watcher,
                    &profiles,
                    &backend
                )
                .unwrap(),
            ProfileTransition::RevertedToBaseline { ref previous_profile_id, .. }
                if previous_profile_id == PROFILE_ID_CS2
        ));
        let final_snap = backend.read_snapshot(None, None).unwrap();
        assert!(!final_snap.g_mode_active);
        assert_eq!(final_snap.active_mode, ThermalMode::Balanced);
        assert_eq!(final_snap.gpu_core_offset_mhz, 0);
        assert_eq!(final_snap.gpu_mem_offset_mhz, 0);
    }

    // --- 5. Manual Override Preservation & Toggle Behavior ---

    #[test]
    fn manual_override_respect_toggle_controls_exit_restoration() {
        let backend = MockHardwareSuite::new();
        let watcher = ToolhelpGameWatcher::with_provider(MockProcessProvider::with_processes([
            "VALORANT-Win64-Shipping.exe",
        ]));
        let profiles = vec![valorant_with_oc_and_red_rgb()];

        // Part A: respect_manual_override = true -> manual changes survive game exit
        let mut engine = ProfileEngine::new(ProfileEngineConfig {
            launch_debounce: Duration::ZERO,
            exit_debounce: Duration::ZERO,
            respect_manual_override: true,
            ..Default::default()
        });
        let t0 = Instant::now();

        assert!(matches!(
            engine.poll_at(t0, &watcher, &profiles, &backend).unwrap(),
            ProfileTransition::Activated { .. }
        ));
        assert!(backend.read_telemetry().unwrap().g_mode_active);

        // User manually switches to Quiet + stock OC while in-game and notifies engine
        backend.set_thermal_mode(ThermalMode::Quiet).unwrap();
        backend.reset_gpu_oc().unwrap();
        assert!(engine.notify_manual_override());
        assert!(engine.is_manual_override_active());

        // Game exits -> manual Quiet mode is preserved!
        watcher.provider().clear();
        assert_eq!(
            engine
                .poll_at(t0 + Duration::from_secs(1), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::ExitPreservedManualOverride {
                previous_profile_id: PROFILE_ID_VALORANT.to_string(),
            }
        );
        assert_eq!(
            backend.read_telemetry().unwrap().active_mode,
            ThermalMode::Quiet
        );
        assert_eq!(engine.phase(), &EnginePhase::Idle);

        // Part B: out-of-band hardware divergence (e.g., physical G-Key toggle) is also detected
        backend.set_thermal_mode(ThermalMode::Balanced).unwrap();
        watcher
            .provider()
            .add_process("VALORANT-Win64-Shipping.exe");
        assert!(matches!(
            engine
                .poll_at(t0 + Duration::from_secs(2), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::Activated { .. }
        ));
        // Mutate hardware directly WITHOUT calling notify_manual_override()
        backend.set_thermal_mode(ThermalMode::Cool).unwrap();
        watcher.provider().clear();
        assert_eq!(
            engine
                .poll_at(t0 + Duration::from_secs(3), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::ExitPreservedManualOverride {
                previous_profile_id: PROFILE_ID_VALORANT.to_string(),
            }
        );
        assert_eq!(
            backend.read_telemetry().unwrap().active_mode,
            ThermalMode::Cool
        );
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_core_offset_mhz,
            75
        );

        // Part C: respect_manual_override = false -> always reverts cleanly to pre-game baseline!
        backend.set_thermal_mode(ThermalMode::Balanced).unwrap();
        backend.reset_gpu_oc().unwrap();
        engine.set_respect_manual_override(false);
        watcher
            .provider()
            .add_process("VALORANT-Win64-Shipping.exe");
        assert!(matches!(
            engine
                .poll_at(t0 + Duration::from_secs(4), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::Activated { .. }
        ));

        // User changes mode & notifies manual override, but toggle is OFF
        backend.set_thermal_mode(ThermalMode::Quiet).unwrap();
        engine.notify_manual_override();

        watcher.provider().clear();
        assert!(matches!(
            engine
                .poll_at(t0 + Duration::from_secs(5), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::RevertedToBaseline { .. }
        ));
        // Baseline (Balanced) is cleanly restored!
        assert_eq!(
            backend.read_telemetry().unwrap().active_mode,
            ThermalMode::Balanced
        );
        assert!(!backend.read_telemetry().unwrap().g_mode_active);
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_core_offset_mhz,
            0
        );
    }

    // --- 6. Multi-Game Priority & Preserved Original Pre-Game Baseline ---

    #[test]
    fn multi_game_priority_switches_cleanly_and_preserves_original_baseline() {
        let backend = MockHardwareSuite::new();
        backend.set_thermal_mode(ThermalMode::Quiet).unwrap();
        backend.set_tcc_offset(12).unwrap();

        let watcher =
            ToolhelpGameWatcher::with_provider(MockProcessProvider::with_processes(["cs2.exe"]));
        // CS2 has OC enabled; Valorant has OC disabled (to verify CS2's OC is cleared on switch)
        let mut valorant_no_oc = valorant_profile();
        valorant_no_oc.apply_gpu_oc = false;
        let profiles = vec![valorant_no_oc, cs2_with_oc()];

        // Default priority: slice order -> Valorant outranks CS2
        let mut engine = ProfileEngine::new(ProfileEngineConfig {
            launch_debounce: Duration::from_secs(3),
            exit_debounce: Duration::from_secs(5),
            ..Default::default()
        });
        let t0 = Instant::now();

        // Start CS2 -> activates CS2 (captures Quiet + TCC 12 baseline)
        engine.poll_at(t0, &watcher, &profiles, &backend).unwrap();
        assert!(matches!(
            engine
                .poll_at(t0 + Duration::from_secs(3), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::Activated { ref profile_id, .. } if profile_id == PROFILE_ID_CS2
        ));
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_core_offset_mhz,
            100
        );

        // Now Valorant ALSO launches while CS2 is running -> higher priority triggers switch!
        watcher
            .provider()
            .add_process("VALORANT-Win64-Shipping.exe");
        let t_val = t0 + Duration::from_secs(10);
        assert!(matches!(
            engine
                .poll_at(t_val, &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::LaunchDebouncing { ref profile_id, .. }
                if profile_id == PROFILE_ID_VALORANT
        ));
        let switched = engine
            .poll_at(
                t_val + Duration::from_secs(3),
                &watcher,
                &profiles,
                &backend,
            )
            .unwrap();
        assert!(matches!(
            switched,
            ProfileTransition::Switched {
                ref from_profile_id,
                ref to_profile_id,
                ..
            } if from_profile_id == PROFILE_ID_CS2 && to_profile_id == PROFILE_ID_VALORANT
        ));
        // CS2's GPU OC must have been cleared back to baseline (0 MHz) since Valorant has apply_gpu_oc = false
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_core_offset_mhz,
            0
        );
        // Original baseline must STILL be Quiet + TCC 12 (not CS2's G-Mode!)
        let saved_baseline = engine.baseline().expect("baseline preserved");
        assert_eq!(saved_baseline.thermal_mode, ThermalMode::Quiet);
        assert_eq!(saved_baseline.tcc_offset_c, Some(12));

        // Explicit priority override: make CS2 outrank Valorant
        engine.set_priority_order(vec![
            PROFILE_ID_CS2.to_string(),
            PROFILE_ID_VALORANT.to_string(),
        ]);
        let t_prio = t_val + Duration::from_secs(5);
        engine
            .poll_at(t_prio, &watcher, &profiles, &backend)
            .unwrap();
        let switched_back = engine
            .poll_at(
                t_prio + Duration::from_secs(3),
                &watcher,
                &profiles,
                &backend,
            )
            .unwrap();
        assert!(matches!(
            switched_back,
            ProfileTransition::Switched {
                ref from_profile_id,
                ref to_profile_id,
                ..
            } if from_profile_id == PROFILE_ID_VALORANT && to_profile_id == PROFILE_ID_CS2
        ));

        // Both games exit -> reverts all the way back to original pre-game Quiet + TCC 12 baseline!
        watcher.provider().clear();
        let t_done = t_prio + Duration::from_secs(10);
        engine
            .poll_at(t_done, &watcher, &profiles, &backend)
            .unwrap();
        assert!(matches!(
            engine
                .poll_at(
                    t_done + Duration::from_secs(5),
                    &watcher,
                    &profiles,
                    &backend
                )
                .unwrap(),
            ProfileTransition::RevertedToBaseline { .. }
        ));
        assert_eq!(
            backend.read_telemetry().unwrap().active_mode,
            ThermalMode::Quiet
        );
        assert_eq!(backend.get_tcc_config().unwrap().current_offset_c, 12);
    }

    // --- 7. Partial Hardware Failure Resilience & Battery Safety ---

    struct PartialFailBackend {
        inner: MockHardwareSuite,
    }

    impl ThermalController for PartialFailBackend {
        fn probe_capabilities(&self) -> CoreResult<ThermalCapabilities> {
            self.inner.probe_capabilities()
        }
        fn read_telemetry(&self) -> CoreResult<ThermalTelemetry> {
            self.inner.read_telemetry()
        }
        fn set_thermal_mode(&self, mode: ThermalMode) -> CoreResult<()> {
            self.inner.set_thermal_mode(mode)
        }
        fn set_g_mode(&self, enabled: bool) -> CoreResult<()> {
            self.inner.set_g_mode(enabled)
        }
        fn set_full_speed(&self, enabled: bool) -> CoreResult<()> {
            self.inner.set_full_speed(enabled)
        }
        fn set_fan_boost(&self, fan_id: u8, boost_percent: u8) -> CoreResult<()> {
            self.inner.set_fan_boost(fan_id, boost_percent)
        }
        fn get_tcc_config(&self) -> CoreResult<TccConfig> {
            Err(CoreError::UnsupportedFeature(
                "TccControl absent on BIOS".to_string(),
            ))
        }
        fn set_tcc_offset(&self, _offset_c: u8) -> CoreResult<()> {
            Err(CoreError::UnsupportedFeature(
                "TccControl absent on BIOS".to_string(),
            ))
        }
        fn get_memory_oc_status(&self) -> CoreResult<MemoryOcStatus> {
            self.inner.get_memory_oc_status()
        }
        fn detect_awcc_conflicts(&self) -> AwccConflictReport {
            self.inner.detect_awcc_conflicts()
        }
    }

    impl RgbController for PartialFailBackend {
        fn probe_device(&self) -> CoreResult<RgbDeviceCapabilities> {
            self.inner.probe_device()
        }
        fn apply_frame(
            &self,
            _colors: &[RgbColor],
            _brightness: u8,
            _zone_config: &RgbZoneConfig,
        ) -> CoreResult<()> {
            Err(CoreError::HidError(
                "single-color EC keyboard has no HID RGB".to_string(),
            ))
        }
        fn set_brightness(&self, _brightness: u8, _zone_config: &RgbZoneConfig) -> CoreResult<()> {
            Err(CoreError::HidError("no HID RGB".to_string()))
        }
        fn apply_state(&self, _state: &RgbState) -> CoreResult<()> {
            Err(CoreError::HidError(
                "single-color EC keyboard has no HID RGB".to_string(),
            ))
        }
        fn turn_off(&self, _zone_config: &RgbZoneConfig) -> CoreResult<()> {
            Err(CoreError::HidError("no HID RGB".to_string()))
        }
        fn probe_zone(&self, _zone_id: u8, _color: RgbColor) -> CoreResult<()> {
            Err(CoreError::HidError("no HID RGB".to_string()))
        }
    }

    impl OverclockController for PartialFailBackend {
        fn probe_gpu(&self) -> CoreResult<GpuCapabilities> {
            self.inner.probe_gpu()
        }
        fn read_gpu_metrics(&self, on_ac_power: bool, game_active: bool) -> CoreResult<GpuMetrics> {
            self.inner.read_gpu_metrics(on_ac_power, game_active)
        }
        fn apply_gpu_oc(&self, config: GpuOcConfig) -> CoreResult<GpuOcConfig> {
            self.inner.apply_gpu_oc(config)
        }
        fn reset_gpu_oc(&self) -> CoreResult<()> {
            self.inner.reset_gpu_oc()
        }
        fn get_bios_oc_report(&self) -> CoreResult<BiosOcReport> {
            self.inner.get_bios_oc_report()
        }
        fn get_power_plan(&self) -> CoreResult<PowerPlanPreset> {
            self.inner.get_power_plan()
        }
        fn set_power_plan(&self, plan: PowerPlanPreset) -> CoreResult<()> {
            self.inner.set_power_plan(plan)
        }
        fn get_cpu_boost_mode(&self) -> CoreResult<PowerBoostMode> {
            self.inner.get_cpu_boost_mode()
        }
        fn set_cpu_boost_mode(&self, mode: PowerBoostMode) -> CoreResult<()> {
            self.inner.set_cpu_boost_mode(mode)
        }
    }

    impl HardwareBackend for PartialFailBackend {
        fn is_mock(&self) -> bool {
            true
        }
        fn device_model(&self) -> String {
            self.inner.device_model()
        }
        fn bios_version(&self) -> String {
            self.inner.bios_version()
        }
        fn is_on_ac_power(&self) -> bool {
            self.inner.is_on_ac_power()
        }
        fn thermal(&self) -> &dyn ThermalController {
            self
        }
        fn rgb(&self) -> &dyn RgbController {
            self
        }
        fn overclock(&self) -> &dyn OverclockController {
            self
        }
        fn game_watcher(&self) -> &dyn GameWatcher {
            &self.inner
        }
    }

    #[test]
    fn apply_profile_collects_partial_warnings_without_aborting_remaining_subsystems() {
        let backend = PartialFailBackend {
            inner: MockHardwareSuite::new(),
        };
        let profile = valorant_with_oc_and_red_rgb();

        let report = apply_profile_to_backend(&profile, &backend);
        assert!(report.has_warnings());
        assert_eq!(report.warnings.len(), 2); // TCC unsupported + HID RGB absent

        // Other subsystems MUST still have succeeded!
        assert!(report.thermal_applied);
        assert!(report.power_plan_applied);
        assert!(report.cpu_boost_applied);
        assert!(report.gpu_oc_applied);
        assert!(!report.tcc_applied);
        assert!(!report.rgb_applied);
        assert!(backend.inner.read_telemetry().unwrap().g_mode_active);
        assert_eq!(
            backend
                .inner
                .read_snapshot(None, None)
                .unwrap()
                .gpu_core_offset_mhz,
            75
        );
    }

    #[test]
    fn battery_power_skips_non_stock_gpu_oc_with_warning() {
        let backend = MockHardwareSuite::new();
        backend.set_ac_power(false).unwrap();
        let profile = valorant_with_oc_and_red_rgb();

        let report = apply_profile_to_backend(&profile, &backend);
        assert!(report.has_warnings());
        assert!(!report.gpu_oc_applied);
        assert!(report.thermal_applied);
        assert!(report.rgb_applied);
        assert_eq!(
            backend
                .read_gpu_metrics(false, true)
                .unwrap()
                .core_offset_mhz,
            0
        );
    }

    #[test]
    fn auto_switch_disable_and_force_revert_work_cleanly() {
        let backend = MockHardwareSuite::new();
        let watcher =
            ToolhelpGameWatcher::with_provider(MockProcessProvider::with_processes(["cs2.exe"]));
        let profiles = vec![cs2_with_oc()];
        let mut engine = ProfileEngine::new(ProfileEngineConfig {
            auto_switch_enabled: false,
            launch_debounce: Duration::ZERO,
            exit_debounce: Duration::ZERO,
            respect_manual_override: true,
        });
        let t0 = Instant::now();

        // Disabled auto-switch ignores running games
        assert_eq!(
            engine.poll_at(t0, &watcher, &profiles, &backend).unwrap(),
            ProfileTransition::NoChange
        );
        assert!(!backend.read_telemetry().unwrap().g_mode_active);

        // Re-enable -> activates immediately
        engine.set_auto_switch_enabled(true);
        assert!(matches!(
            engine
                .poll_at(t0 + Duration::from_secs(1), &watcher, &profiles, &backend)
                .unwrap(),
            ProfileTransition::Activated { .. }
        ));
        assert!(backend.read_telemetry().unwrap().g_mode_active);

        // Force revert on app shutdown cleanly restores baseline even while game still runs
        let report = engine
            .force_revert_to_baseline(&backend)
            .expect("baseline was active");
        assert!(report.is_clean());
        assert_eq!(engine.phase(), &EnginePhase::Idle);
        assert!(!backend.read_telemetry().unwrap().g_mode_active);
        assert_eq!(
            backend
                .read_snapshot(None, None)
                .unwrap()
                .gpu_core_offset_mhz,
            0
        );
    }
}
