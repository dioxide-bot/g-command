//! Vanguard-safe NVIDIA NVAPI GPU overclocking, Dell BIOS OC advisor, and Windows Power Plan crate.
//!
//! 100% ring-3 user-mode using signed Microsoft (`PowrProf.dll`) and NVIDIA (`System32\nvapi64.dll`)
//! APIs with zero custom kernel drivers and zero cross-process memory handles.

pub mod bios_advisor;
pub mod controller;
pub mod nvapi_ffi;
pub mod power_plan;
pub mod watchdog;

pub use bios_advisor::{
    bios_version_at_least, classify_dell_model, BiosOcAdvisor, BiosProbeInput, DellModelFamily,
};
pub use controller::SystemOverclockController;
pub use gcommand_core;
#[cfg(windows)]
pub use nvapi_ffi::WindowsNvApiBackend;
pub use nvapi_ffi::{
    detect_nvapi_backend, make_nvapi_version, query_system_ac_power, ClockRangeMhz, NvApiBackend,
    NvApiProbeInfo, NvApiTelemetrySample, UnavailableNvApiBackend, NVAPI_CLOCK_DOMAIN_GRAPHICS,
    NVAPI_CLOCK_DOMAIN_MEMORY, NVAPI_CLOCK_TYPE_BASE, NVAPI_CLOCK_TYPE_BOOST,
    NVAPI_CLOCK_TYPE_CURRENT, NVAPI_GPU_NOT_POWERED, NVAPI_ID_ENUM_PHYSICAL_GPUS,
    NVAPI_ID_GPU_CLIENT_POWER_TOPOLOGY_GET_STATUS, NVAPI_ID_GPU_GET_ALL_CLOCK_FREQUENCIES,
    NVAPI_ID_GPU_GET_DYNAMIC_PSTATES_INFO_EX, NVAPI_ID_GPU_GET_FULL_NAME,
    NVAPI_ID_GPU_GET_PSTATES20, NVAPI_ID_GPU_GET_THERMAL_SETTINGS, NVAPI_ID_GPU_SET_PSTATES20,
    NVAPI_ID_INITIALIZE, NVAPI_ID_UNLOAD, NVAPI_OK, NVAPI_PSTATE_P0, NVAPI_THERMAL_TARGET_ALL,
    NVAPI_THERMAL_TARGET_GPU, NV_GPU_CLOCK_DOMAIN, NV_GPU_CLOCK_FREQUENCIES,
    NV_GPU_CLOCK_FREQUENCIES_VER2, NV_GPU_DYNAMIC_PSTATES_INFO_EX,
    NV_GPU_DYNAMIC_PSTATES_INFO_EX_VER1, NV_GPU_DYNAMIC_PSTATE_UTILIZATION,
    NV_GPU_PERF_PSTATES20_INFO, NV_GPU_PERF_PSTATES20_INFO_VER2, NV_GPU_PERF_PSTATES20_OVERVOLTAGE,
    NV_GPU_PERF_PSTATES20_PARAM_DELTA, NV_GPU_PERF_PSTATES20_PARAM_DELTA_RANGE,
    NV_GPU_PERF_PSTATES20_PSTATE_ENTRY, NV_GPU_PSTATE20_BASE_VOLTAGE_ENTRY_V1,
    NV_GPU_PSTATE20_CLOCK_DATA, NV_GPU_PSTATE20_CLOCK_ENTRY_V1, NV_GPU_PSTATE20_CLOCK_RANGE,
    NV_GPU_PSTATE20_CLOCK_SINGLE, NV_GPU_THERMAL_SENSOR, NV_GPU_THERMAL_SETTINGS,
    NV_GPU_THERMAL_SETTINGS_VER2,
};
#[cfg(windows)]
pub use power_plan::WindowsPowerBackend;
pub use power_plan::{
    detect_power_backend, fallback_boost_mode_for_plan, power_plan_guid, PowerBackend,
    UnavailablePowerBackend, WinGuidParts, GUID_PERFBOOSTMODE, GUID_PROCESSOR_SETTINGS_SUBGROUP,
};
pub use watchdog::OcSafetyWatchdog;

#[cfg(test)]
mod tests {
    use std::mem::{align_of, offset_of, size_of};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use gcommand_core::error::{CoreError, CoreResult};
    use gcommand_core::safety::{
        DirtyShutdownLock, OcPollResult, ThermalGuardAction, GPU_CORE_OFFSET_MAX_MHZ,
        GPU_CORE_OFFSET_MIN_MHZ, GPU_MEM_OFFSET_MAX_MHZ, GPU_MEM_OFFSET_MIN_MHZ,
    };
    use gcommand_core::traits::OverclockController;
    use gcommand_core::types::{
        BiosOcStatus, GpuOcConfig, MemoryOcStatus, PowerBoostMode, PowerPlanPreset,
        SafetyAlertKind, TccConfig,
    };
    use tempfile::tempdir;

    use super::*;

    // --- Test Mock Backends ---

    #[derive(Debug)]
    struct MockNvApiState {
        available: bool,
        gpu_name: String,
        driver_core_range_mhz: Option<(i32, i32)>,
        driver_mem_range_mhz: Option<(i32, i32)>,
        supports_oc: bool,
        current_offsets: GpuOcConfig,
        applied_history: Vec<GpuOcConfig>,
        last_payload: Option<NV_GPU_PERF_PSTATES20_INFO>,
        temp_c: Option<f32>,
        core_clock_mhz: Option<u32>,
        mem_clock_mhz: Option<u32>,
        core_util: Option<u8>,
        mem_util: Option<u8>,
        dgpu_sleeping: bool,
        fail_next_set: bool,
    }

    impl Default for MockNvApiState {
        fn default() -> Self {
            Self {
                available: true,
                gpu_name: "NVIDIA GeForce RTX 4060 Laptop GPU".to_string(),
                driver_core_range_mhz: Some((-250, 175)),
                driver_mem_range_mhz: Some((-500, 1000)),
                supports_oc: true,
                current_offsets: GpuOcConfig::stock(),
                applied_history: Vec::new(),
                last_payload: None,
                temp_c: Some(64.0),
                core_clock_mhz: Some(2150),
                mem_clock_mhz: Some(8000),
                core_util: Some(45),
                mem_util: Some(28),
                dgpu_sleeping: false,
                fail_next_set: false,
            }
        }
    }

    struct MockNvApiBackend {
        state: Arc<Mutex<MockNvApiState>>,
        telemetry_reads: Arc<AtomicUsize>,
    }

    impl MockNvApiBackend {
        fn new(state: Arc<Mutex<MockNvApiState>>, telemetry_reads: Arc<AtomicUsize>) -> Self {
            Self {
                state,
                telemetry_reads,
            }
        }
    }

    impl NvApiBackend for MockNvApiBackend {
        fn is_available(&self) -> bool {
            self.state.lock().unwrap().available
        }

        fn probe(&self) -> CoreResult<NvApiProbeInfo> {
            let st = self.state.lock().unwrap();
            if !st.available {
                return Err(CoreError::HardwareUnavailable("mock unavailable".into()));
            }
            Ok(NvApiProbeInfo {
                gpu_name: st.gpu_name.clone(),
                driver_core_range_mhz: st.driver_core_range_mhz,
                driver_mem_range_mhz: st.driver_mem_range_mhz,
                supports_oc: st.supports_oc,
            })
        }

        fn read_telemetry(&self) -> CoreResult<NvApiTelemetrySample> {
            self.telemetry_reads.fetch_add(1, Ordering::SeqCst);
            let st = self.state.lock().unwrap();
            Ok(NvApiTelemetrySample {
                gpu_temp_c: st.temp_c,
                core_clock_mhz: st.core_clock_mhz,
                mem_clock_mhz: st.mem_clock_mhz,
                core_utilization_percent: st.core_util,
                mem_utilization_percent: st.mem_util,
                power_draw_watts: Some(85.0),
                current_offsets: st.current_offsets,
                gpu_not_powered: false,
            })
        }

        fn set_p0_offsets(&self, config: GpuOcConfig) -> CoreResult<()> {
            let mut st = self.state.lock().unwrap();
            if st.fail_next_set {
                st.fail_next_set = false;
                return Err(CoreError::NvapiError("simulated NVAPI write error".into()));
            }
            let payload = NV_GPU_PERF_PSTATES20_INFO::for_p0_clock_offsets(config);
            payload.validate_voltage_safety()?;
            st.current_offsets = config;
            st.applied_history.push(config);
            st.last_payload = Some(payload);
            Ok(())
        }

        fn is_dgpu_sleeping(&self) -> bool {
            self.state.lock().unwrap().dgpu_sleeping
        }
    }

    struct MockPowerBackend {
        plan: Mutex<PowerPlanPreset>,
        boost: Mutex<PowerBoostMode>,
        s0ix_mode: AtomicBool,
    }

    impl MockPowerBackend {
        fn new() -> Self {
            Self {
                plan: Mutex::new(PowerPlanPreset::Balanced),
                boost: Mutex::new(PowerBoostMode::EfficientAggressive),
                s0ix_mode: AtomicBool::new(false),
            }
        }
    }

    impl PowerBackend for MockPowerBackend {
        fn get_power_plan(&self) -> CoreResult<PowerPlanPreset> {
            Ok(*self.plan.lock().unwrap())
        }

        fn set_power_plan(&self, plan: PowerPlanPreset) -> CoreResult<()> {
            if self.s0ix_mode.load(Ordering::Relaxed)
                && matches!(
                    plan,
                    PowerPlanPreset::HighPerformance | PowerPlanPreset::UltimatePerformance
                )
            {
                *self.boost.lock().unwrap() = fallback_boost_mode_for_plan(plan);
                return Ok(());
            }
            *self.plan.lock().unwrap() = plan;
            Ok(())
        }

        fn get_cpu_boost_mode(&self) -> CoreResult<PowerBoostMode> {
            Ok(*self.boost.lock().unwrap())
        }

        fn set_cpu_boost_mode(&self, mode: PowerBoostMode) -> CoreResult<()> {
            *self.boost.lock().unwrap() = mode;
            Ok(())
        }
    }

    // --- 1. NVAPI Struct ABI Invariants, Version Headers & Voltage Safety ---

    #[test]
    fn nvapi_struct_abi_sizes_alignments_and_version_headers_match_spec() {
        // Verified C struct sizes & alignments (#pragma pack(push, 8) with 4-byte scalars)
        assert_eq!(size_of::<NV_GPU_PERF_PSTATES20_PARAM_DELTA_RANGE>(), 8);
        assert_eq!(size_of::<NV_GPU_PERF_PSTATES20_PARAM_DELTA>(), 12);
        assert_eq!(size_of::<NV_GPU_PSTATE20_BASE_VOLTAGE_ENTRY_V1>(), 24);
        assert_eq!(size_of::<NV_GPU_PSTATE20_CLOCK_DATA>(), 20);
        assert_eq!(size_of::<NV_GPU_PSTATE20_CLOCK_ENTRY_V1>(), 44);
        assert_eq!(size_of::<NV_GPU_PERF_PSTATES20_PSTATE_ENTRY>(), 456);
        assert_eq!(size_of::<NV_GPU_PERF_PSTATES20_OVERVOLTAGE>(), 100);
        assert_eq!(size_of::<NV_GPU_PERF_PSTATES20_INFO>(), 7416);
        assert_eq!(align_of::<NV_GPU_PERF_PSTATES20_INFO>(), 4);

        // Exact official NVAPI v2 version header (7416 = 0x1CF8 | (2 << 16))
        assert_eq!(NV_GPU_PERF_PSTATES20_INFO_VER2, 0x0002_1CF8);

        // Field offsets in NV_GPU_PERF_PSTATES20_INFO
        assert_eq!(offset_of!(NV_GPU_PERF_PSTATES20_INFO, version), 0);
        assert_eq!(offset_of!(NV_GPU_PERF_PSTATES20_INFO, flags), 4);
        assert_eq!(offset_of!(NV_GPU_PERF_PSTATES20_INFO, num_pstates), 8);
        assert_eq!(offset_of!(NV_GPU_PERF_PSTATES20_INFO, num_clocks), 12);
        assert_eq!(
            offset_of!(NV_GPU_PERF_PSTATES20_INFO, num_base_voltages),
            16
        );
        assert_eq!(offset_of!(NV_GPU_PERF_PSTATES20_INFO, p_states), 20);
        assert_eq!(offset_of!(NV_GPU_PERF_PSTATES20_INFO, over_voltage), 7316);

        // Telemetry structs
        assert_eq!(size_of::<NV_GPU_THERMAL_SENSOR>(), 20);
        assert_eq!(size_of::<NV_GPU_THERMAL_SETTINGS>(), 68);
        assert_eq!(NV_GPU_THERMAL_SETTINGS_VER2, 0x0002_0044);

        assert_eq!(size_of::<NV_GPU_CLOCK_DOMAIN>(), 8);
        assert_eq!(size_of::<NV_GPU_CLOCK_FREQUENCIES>(), 264);
        assert_eq!(NV_GPU_CLOCK_FREQUENCIES_VER2, 0x0002_0108);

        assert_eq!(size_of::<NV_GPU_DYNAMIC_PSTATE_UTILIZATION>(), 8);
        assert_eq!(size_of::<NV_GPU_DYNAMIC_PSTATES_INFO_EX>(), 72);
        assert_eq!(NV_GPU_DYNAMIC_PSTATES_INFO_EX_VER1, 0x0001_0048);

        // Verified interface IDs from HARDWARE_SPEC.md §3.3
        assert_eq!(NVAPI_ID_INITIALIZE, 0x0150_E828);
        assert_eq!(NVAPI_ID_UNLOAD, 0xD22B_DD7E);
        assert_eq!(NVAPI_ID_ENUM_PHYSICAL_GPUS, 0xE5AC_921F);
        assert_eq!(NVAPI_ID_GPU_GET_FULL_NAME, 0xCEEE_8E9F);
        assert_eq!(NVAPI_ID_GPU_GET_THERMAL_SETTINGS, 0xE364_0A56);
        assert_eq!(NVAPI_ID_GPU_GET_ALL_CLOCK_FREQUENCIES, 0xDCB6_16C3);
        assert_eq!(NVAPI_ID_GPU_GET_DYNAMIC_PSTATES_INFO_EX, 0x60DE_D2ED);
        assert_eq!(NVAPI_ID_GPU_CLIENT_POWER_TOPOLOGY_GET_STATUS, 0xEDCF_624E);
        assert_eq!(NVAPI_ID_GPU_GET_PSTATES20, 0x6FF8_1213);
        assert_eq!(NVAPI_ID_GPU_SET_PSTATES20, 0x0F4D_AE6B);
    }

    #[test]
    fn nvapi_pstates20_khz_conversion_and_voltage_lock_invariant() {
        let cfg = GpuOcConfig {
            core_offset_mhz: 125,
            mem_offset_mhz: -250,
        };
        let payload = NV_GPU_PERF_PSTATES20_INFO::for_p0_clock_offsets(cfg);

        assert_eq!(payload.version, NV_GPU_PERF_PSTATES20_INFO_VER2);
        assert_eq!(payload.num_pstates, 1);
        assert_eq!(payload.num_clocks, 2);
        assert_eq!(payload.num_base_voltages, 0);
        assert_eq!(payload.over_voltage.num_voltages, 0);
        assert!(payload.validate_voltage_safety().is_ok());

        let p0 = &payload.p_states[0];
        assert_eq!(p0.pstate_id, NVAPI_PSTATE_P0);
        assert_eq!(p0.clocks[0].domain_id, NVAPI_CLOCK_DOMAIN_GRAPHICS);
        assert_eq!(p0.clocks[0].frequency_delta_khz.value, 125_000);
        assert_eq!(p0.clocks[1].domain_id, NVAPI_CLOCK_DOMAIN_MEMORY);
        assert_eq!(p0.clocks[1].frequency_delta_khz.value, -250_000);

        // Round-trip extraction
        assert_eq!(payload.extract_p0_current_offsets_mhz(), cfg);

        // Stock reset payload zeros both domains and locks voltages
        let reset = NV_GPU_PERF_PSTATES20_INFO::for_stock_reset();
        assert_eq!(reset.num_base_voltages, 0);
        assert_eq!(reset.over_voltage.num_voltages, 0);
        assert_eq!(reset.p_states[0].clocks[0].frequency_delta_khz.value, 0);
        assert_eq!(reset.p_states[0].clocks[1].frequency_delta_khz.value, 0);

        // Voltage tampering MUST fail validation
        let mut tampered = payload;
        tampered.num_base_voltages = 1;
        assert!(matches!(
            tampered.validate_voltage_safety(),
            Err(CoreError::SafetyViolation(_))
        ));

        let mut tampered_ov = payload;
        tampered_ov.over_voltage.num_voltages = 1;
        assert!(matches!(
            tampered_ov.validate_voltage_safety(),
            Err(CoreError::SafetyViolation(_))
        ));
    }

    #[test]
    fn nvapi_telemetry_struct_extractors_filter_invalid_values() {
        let mut thermal = NV_GPU_THERMAL_SETTINGS::new_v2();
        thermal.count = 1;
        thermal.sensor[0].target = NVAPI_THERMAL_TARGET_GPU;
        thermal.sensor[0].current_temp = 74;
        assert_eq!(thermal.gpu_core_temp_c(), Some(74.0));

        thermal.sensor[0].current_temp = 0;
        assert_eq!(thermal.gpu_core_temp_c(), None);
        thermal.sensor[0].current_temp = 250;
        assert_eq!(thermal.gpu_core_temp_c(), None);

        let mut clocks = NV_GPU_CLOCK_FREQUENCIES::new_v2(NVAPI_CLOCK_TYPE_CURRENT);
        clocks.domain[NVAPI_CLOCK_DOMAIN_GRAPHICS as usize] = NV_GPU_CLOCK_DOMAIN {
            flags: 1,
            frequency: 2_310_000,
        };
        clocks.domain[NVAPI_CLOCK_DOMAIN_MEMORY as usize] = NV_GPU_CLOCK_DOMAIN {
            flags: 1,
            frequency: 8_001_000,
        };
        assert_eq!(clocks.core_clock_mhz(), Some(2310));
        assert_eq!(clocks.mem_clock_mhz(), Some(8001));

        let mut dyn_info = NV_GPU_DYNAMIC_PSTATES_INFO_EX::new_v1();
        dyn_info.utilization[0] = NV_GPU_DYNAMIC_PSTATE_UTILIZATION {
            flags: 1,
            percentage: 92,
        };
        dyn_info.utilization[1] = NV_GPU_DYNAMIC_PSTATE_UTILIZATION {
            flags: 1,
            percentage: 61,
        };
        assert_eq!(dyn_info.core_utilization_percent(), Some(92));
        assert_eq!(dyn_info.mem_utilization_percent(), Some(61));
    }

    // --- 2. Clamp Intersection, Optimus D3cold Guard & Power Plan GUIDs ---

    #[test]
    fn probe_intersects_driver_ranges_with_hard_clamps_and_enforces_on_apply() {
        let dir = tempdir().unwrap();
        let state = Arc::new(Mutex::new(MockNvApiState {
            driver_core_range_mhz: Some((-250, 175)), // Stricter than hard [-300, +200]
            driver_mem_range_mhz: Some((-800, 1200)), // Wider than hard [-500, +600]
            ..MockNvApiState::default()
        }));
        let reads = Arc::new(AtomicUsize::new(0));
        let ctrl = SystemOverclockController::new(
            Box::new(MockNvApiBackend::new(state.clone(), reads)),
            Box::new(MockPowerBackend::new()),
            BiosProbeInput::default(),
            dir.path().join("oc_active.lock"),
        );

        let caps = ctrl.probe_gpu().unwrap();
        assert!(caps.nvapi_available);
        assert!(caps.supports_oc);
        assert!(caps.limits.voltage_locked);
        assert_eq!(caps.limits.core_min_mhz, -250);
        assert_eq!(caps.limits.core_max_mhz, 175);
        assert_eq!(caps.limits.mem_min_mhz, GPU_MEM_OFFSET_MIN_MHZ);
        assert_eq!(caps.limits.mem_max_mhz, GPU_MEM_OFFSET_MAX_MHZ);
        assert!(caps.limits.core_min_mhz >= GPU_CORE_OFFSET_MIN_MHZ);
        assert!(caps.limits.core_max_mhz <= GPU_CORE_OFFSET_MAX_MHZ);

        // Request above driver core max (+175) and above hard mem max (+600)
        let applied = ctrl
            .apply_gpu_oc(GpuOcConfig {
                core_offset_mhz: 200,
                mem_offset_mhz: 900,
            })
            .unwrap();
        assert_eq!(applied.core_offset_mhz, 175);
        assert_eq!(applied.mem_offset_mhz, 600);

        // Verify actual NVAPI payload sent in kHz with 0 voltages
        let last = state.lock().unwrap().last_payload.unwrap();
        assert_eq!(last.num_base_voltages, 0);
        assert_eq!(last.over_voltage.num_voltages, 0);
        assert_eq!(
            last.p_states[0].clocks[0].frequency_delta_khz.value,
            175_000
        );
        assert_eq!(
            last.p_states[0].clocks[1].frequency_delta_khz.value,
            600_000
        );

        ctrl.reset_to_stock().unwrap();
    }

    #[test]
    fn optimus_d3cold_battery_guard_skips_nvapi_polling_on_dc_idle() {
        let dir = tempdir().unwrap();
        let state = Arc::new(Mutex::new(MockNvApiState::default()));
        let reads = Arc::new(AtomicUsize::new(0));
        let ctrl = SystemOverclockController::new(
            Box::new(MockNvApiBackend::new(state, reads.clone())),
            Box::new(MockPowerBackend::new()),
            BiosProbeInput::default(),
            dir.path().join("oc_active.lock"),
        );

        // On DC battery, no game active -> MUST NOT call nvapi.read_telemetry()!
        let dc_idle = ctrl.read_gpu_metrics(false, false).unwrap();
        assert!(dc_idle.sleeping_d3cold);
        assert_eq!(dc_idle.gpu_temp_c, None);
        assert_eq!(reads.load(Ordering::SeqCst), 0);

        // On DC battery, game IS active -> allowed to poll
        let dc_gaming = ctrl.read_gpu_metrics(false, true).unwrap();
        assert!(!dc_gaming.sleeping_d3cold);
        assert_eq!(dc_gaming.gpu_temp_c, Some(64.0));
        assert_eq!(reads.load(Ordering::SeqCst), 1);

        // On AC power -> polls normally
        let ac_idle = ctrl.read_gpu_metrics(true, false).unwrap();
        assert!(!ac_idle.sleeping_d3cold);
        assert_eq!(ac_idle.gpu_temp_c, Some(64.0));
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn power_plan_guids_and_perfboostmode_roundtrip() {
        assert_eq!(
            GUID_PROCESSOR_SETTINGS_SUBGROUP.to_canonical_string(),
            PowerBoostMode::SUBGROUP_GUID
        );
        assert_eq!(
            GUID_PERFBOOSTMODE.to_canonical_string(),
            PowerBoostMode::SETTING_GUID
        );
        assert_eq!(
            WinGuidParts::parse(PowerBoostMode::SETTING_GUID).unwrap(),
            GUID_PERFBOOSTMODE
        );

        for plan in [
            PowerPlanPreset::PowerSaver,
            PowerPlanPreset::Balanced,
            PowerPlanPreset::HighPerformance,
            PowerPlanPreset::UltimatePerformance,
        ] {
            let parts = power_plan_guid(plan);
            assert_eq!(parts.to_canonical_string(), plan.guid_str());
            assert_eq!(parts.to_power_plan_preset(), Some(plan));
            assert_eq!(WinGuidParts::parse(plan.guid_str()).unwrap(), parts);
        }

        // Verify PowerPlan & PERFBOOSTMODE delegation through controller
        let dir = tempdir().unwrap();
        let ctrl = SystemOverclockController::new(
            Box::new(UnavailableNvApiBackend),
            Box::new(MockPowerBackend::new()),
            BiosProbeInput::default(),
            dir.path().join("oc_active.lock"),
        );
        ctrl.set_power_plan(PowerPlanPreset::UltimatePerformance)
            .unwrap();
        assert_eq!(
            ctrl.get_power_plan().unwrap(),
            PowerPlanPreset::UltimatePerformance
        );
        ctrl.set_cpu_boost_mode(PowerBoostMode::Aggressive).unwrap();
        assert_eq!(
            ctrl.get_cpu_boost_mode().unwrap(),
            PowerBoostMode::Aggressive
        );
    }

    // --- 3. 15-Second Unconfirmed Rollback, Dirty-Shutdown Recovery, Thermal Auto-Revert & Drop ---

    #[test]
    fn preview_gpu_oc_rolls_back_after_15s_if_unconfirmed_and_locks_when_confirmed() {
        let dir = tempdir().unwrap();
        let lock_path = dir.path().join("oc_active.lock");
        let state = Arc::new(Mutex::new(MockNvApiState::default()));
        let reads = Arc::new(AtomicUsize::new(0));
        let ctrl = SystemOverclockController::new(
            Box::new(MockNvApiBackend::new(state.clone(), reads)),
            Box::new(MockPowerBackend::new()),
            BiosProbeInput::default(),
            &lock_path,
        );

        let t0 = Instant::now();
        let pending = ctrl
            .preview_gpu_oc_at(
                t0,
                GpuOcConfig {
                    core_offset_mhz: 100,
                    mem_offset_mhz: 300,
                },
            )
            .unwrap();
        assert!(pending.pending);
        assert_eq!(pending.remaining_secs, 15);
        assert!(lock_path.exists());
        assert_eq!(
            state.lock().unwrap().current_offsets,
            GpuOcConfig {
                core_offset_mhz: 100,
                mem_offset_mhz: 300,
            }
        );

        // Still pending at +14s
        assert_eq!(
            ctrl.poll_confirmation_at(t0 + Duration::from_secs(14))
                .unwrap(),
            OcPollResult::Pending { remaining_secs: 1 }
        );

        // At +15s unconfirmed -> automatically reverts hardware to 0/0 stock and clears lock!
        let expired = ctrl
            .poll_confirmation_at(t0 + Duration::from_secs(15))
            .unwrap();
        assert!(matches!(
            expired,
            OcPollResult::TimedOutRevert {
                revert_to,
                ..
            } if revert_to.is_stock()
        ));
        assert_eq!(state.lock().unwrap().current_offsets, GpuOcConfig::stock());
        assert!(!lock_path.exists());
        assert!(ctrl
            .alerts()
            .iter()
            .any(|a| a.kind == SafetyAlertKind::OcRevertedTimeout));

        // Second preview confirmed within 15s stays active
        let t1 = t0 + Duration::from_secs(20);
        ctrl.preview_gpu_oc_at(
            t1,
            GpuOcConfig {
                core_offset_mhz: 75,
                mem_offset_mhz: 200,
            },
        )
        .unwrap();
        let locked = ctrl.confirm_gpu_oc_at(t1 + Duration::from_secs(5)).unwrap();
        assert_eq!(locked.core_offset_mhz, 75);
        assert_eq!(locked.mem_offset_mhz, 200);
        assert_eq!(
            ctrl.poll_confirmation_at(t1 + Duration::from_secs(30))
                .unwrap(),
            OcPollResult::Idle
        );
        assert!(lock_path.exists());

        // Clean stock reset removes lockfile
        ctrl.reset_to_stock().unwrap();
        assert!(!lock_path.exists());
    }

    #[test]
    fn dirty_shutdown_lock_forces_stock_reset_and_reports_recovery_on_startup() {
        let dir = tempdir().unwrap();
        let lock_path = dir.path().join("oc_active.lock");

        // Simulate a prior process crashing/BSODing while +120/+350 MHz OC was active
        let stale_lock = DirtyShutdownLock::new(&lock_path);
        stale_lock
            .acquire(GpuOcConfig {
                core_offset_mhz: 120,
                mem_offset_mhz: 350,
            })
            .unwrap();
        assert!(lock_path.exists());

        let state = Arc::new(Mutex::new(MockNvApiState {
            current_offsets: GpuOcConfig {
                core_offset_mhz: 120,
                mem_offset_mhz: 350,
            },
            ..MockNvApiState::default()
        }));
        let reads = Arc::new(AtomicUsize::new(0));

        let ctrl = SystemOverclockController::new(
            Box::new(MockNvApiBackend::new(state.clone(), reads)),
            Box::new(MockPowerBackend::new()),
            BiosProbeInput::default(),
            &lock_path,
        );

        // Lock cleared, hardware forced to 0/0 stock, recovery payload + alert recorded!
        assert!(!lock_path.exists());
        assert_eq!(state.lock().unwrap().current_offsets, GpuOcConfig::stock());
        assert_eq!(
            state.lock().unwrap().applied_history,
            vec![GpuOcConfig::stock()]
        );

        let recovered = ctrl
            .dirty_shutdown_recovered()
            .expect("dirty shutdown recovery must be reported");
        assert_eq!(recovered.core_offset_mhz, 120);
        assert_eq!(recovered.mem_offset_mhz, 350);
        assert!(ctrl
            .alerts()
            .iter()
            .any(|a| a.kind == SafetyAlertKind::DirtyShutdownReset));
    }

    #[test]
    fn thermal_guard_auto_reverts_active_oc_after_sustained_high_temp() {
        let dir = tempdir().unwrap();
        let lock_path = dir.path().join("oc_active.lock");
        let state = Arc::new(Mutex::new(MockNvApiState::default()));
        let reads = Arc::new(AtomicUsize::new(0));

        let ctrl = SystemOverclockController::new(
            Box::new(MockNvApiBackend::new(state.clone(), reads)),
            Box::new(MockPowerBackend::new()),
            BiosProbeInput::default(),
            &lock_path,
        );

        ctrl.apply_gpu_oc(GpuOcConfig {
            core_offset_mhz: 100,
            mem_offset_mhz: 250,
        })
        .unwrap();
        assert!(lock_path.exists());

        let t0 = Instant::now();
        // Elevated at t0 and +9s (not yet reverted)
        assert!(matches!(
            ctrl.evaluate_thermal_guard_at(t0, Some(82.0), Some(88.0))
                .unwrap(),
            ThermalGuardAction::Elevated {
                elapsed_secs: 0,
                ..
            }
        ));
        assert!(matches!(
            ctrl.evaluate_thermal_guard_at(t0 + Duration::from_secs(9), Some(82.0), Some(89.0))
                .unwrap(),
            ThermalGuardAction::Elevated {
                elapsed_secs: 9,
                ..
            }
        ));
        assert_eq!(state.lock().unwrap().current_offsets.core_offset_mhz, 100);

        // At +10s sustained >= 87°C -> emergency revert to stock 0/0 MHz & clear lock!
        assert!(matches!(
            ctrl.evaluate_thermal_guard_at(t0 + Duration::from_secs(10), Some(82.0), Some(87.0))
                .unwrap(),
            ThermalGuardAction::EmergencyRevert { .. }
        ));
        assert_eq!(state.lock().unwrap().current_offsets, GpuOcConfig::stock());
        assert!(!lock_path.exists());
        assert!(ctrl
            .alerts()
            .iter()
            .any(|a| a.kind == SafetyAlertKind::ThermalThrottleGuard));
    }

    #[test]
    fn drop_safety_net_resets_gpu_to_stock_and_clears_lockfile() {
        let dir = tempdir().unwrap();
        let lock_path = dir.path().join("oc_active.lock");
        let state = Arc::new(Mutex::new(MockNvApiState::default()));
        let reads = Arc::new(AtomicUsize::new(0));

        {
            let ctrl = SystemOverclockController::new(
                Box::new(MockNvApiBackend::new(state.clone(), reads)),
                Box::new(MockPowerBackend::new()),
                BiosProbeInput::default(),
                &lock_path,
            );
            ctrl.apply_gpu_oc(GpuOcConfig {
                core_offset_mhz: 90,
                mem_offset_mhz: 200,
            })
            .unwrap();
            assert!(lock_path.exists());
            assert_eq!(state.lock().unwrap().current_offsets.core_offset_mhz, 90);
            // Controller drops here without explicit reset_to_stock()!
        }

        // Drop MUST have reset clocks to 0/0 and removed `oc_active.lock`
        assert_eq!(state.lock().unwrap().current_offsets, GpuOcConfig::stock());
        assert!(!lock_path.exists());
    }

    #[test]
    fn battery_unplug_resets_active_gpu_oc_to_stock() {
        let dir = tempdir().unwrap();
        let lock_path = dir.path().join("oc_active.lock");
        let state = Arc::new(Mutex::new(MockNvApiState::default()));
        let reads = Arc::new(AtomicUsize::new(0));

        let ctrl = SystemOverclockController::new(
            Box::new(MockNvApiBackend::new(state.clone(), reads)),
            Box::new(MockPowerBackend::new()),
            BiosProbeInput::default(),
            &lock_path,
        );

        ctrl.apply_gpu_oc(GpuOcConfig {
            core_offset_mhz: 80,
            mem_offset_mhz: 200,
        })
        .unwrap();

        assert!(ctrl.handle_power_source_change(false).unwrap());
        assert_eq!(state.lock().unwrap().current_offsets, GpuOcConfig::stock());
        assert!(!lock_path.exists());
        assert!(ctrl
            .alerts()
            .iter()
            .any(|a| a.kind == SafetyAlertKind::BatteryOcReset));
    }

    // --- 4. BIOS OC Advisor Tests ---

    #[test]
    fn bios_advisor_builds_model_specific_g15_5530_and_g16_7630_reports() {
        // Dell G15 5530 on BIOS 1.14.0 with live WMI TCC
        let report_5530 = BiosOcAdvisor::build_report(&BiosProbeInput {
            device_model: "Dell G15 5530".to_string(),
            bios_version: "1.14.0".to_string(),
            tcc: TccConfig {
                supported: true,
                max_tcc_c: 100,
                max_offset_c: 15,
                current_offset_c: 10,
            },
            memory_oc: MemoryOcStatus {
                supported: true,
                current_xmp_profile: 0,
            },
            supports_g_mode: true,
            dcim_sysman_available: false,
            dcim_overclock_enabled: None,
        });

        assert_eq!(report_5530.status, BiosOcStatus::LockedInBios);
        assert_eq!(report_5530.tcc.effective_limit_c(), 90);
        assert!(report_5530.memory_oc.supported);
        let joined = report_5530.unlock_instructions.join("\n");
        assert!(joined.contains("F2"));
        assert!(joined.contains("Performance -> Overclocking Feature"));
        assert!(joined.contains("1.2.1+"));
        assert!(joined.contains("90°C"));

        // Older BIOS 1.1.0 on G16 7630 warns to update to BIOS v1.2.1+ first
        let report_old_bios = BiosOcAdvisor::build_report(&BiosProbeInput {
            device_model: "Dell G16 7630".to_string(),
            bios_version: "1.1.0".to_string(),
            tcc: TccConfig::default(),
            memory_oc: MemoryOcStatus::default(),
            supports_g_mode: true,
            dcim_sysman_available: false,
            dcim_overclock_enabled: None,
        });
        assert!(report_old_bios.unlock_instructions[0].contains("v1.2.1"));
        assert_eq!(bios_version_at_least("1.1.0", 1, 2, 1), Some(false));
        assert_eq!(bios_version_at_least("1.2.1", 1, 2, 1), Some(true));
        assert_eq!(bios_version_at_least("1.14.0", 1, 2, 1), Some(true));

        // When optional `root\dcim\sysman` confirms OC enabled -> Enabled
        let report_enabled = BiosOcAdvisor::build_report(&BiosProbeInput {
            device_model: "Dell G16 7630".to_string(),
            bios_version: "1.15.0".to_string(),
            tcc: TccConfig::default(),
            memory_oc: MemoryOcStatus::default(),
            supports_g_mode: true,
            dcim_sysman_available: true,
            dcim_overclock_enabled: Some(true),
        });
        assert_eq!(report_enabled.status, BiosOcStatus::Enabled);
        assert!(report_enabled.dcim_sysman_available);

        // Legacy Dell G5 5500 references Advanced -> Performance Options
        let report_g5 = BiosOcAdvisor::build_report(&BiosProbeInput {
            device_model: "Dell G5 5500".to_string(),
            bios_version: "1.20.0".to_string(),
            tcc: TccConfig::default(),
            memory_oc: MemoryOcStatus::default(),
            supports_g_mode: true,
            dcim_sysman_available: false,
            dcim_overclock_enabled: None,
        });
        assert_eq!(report_g5.status, BiosOcStatus::Unsupported);
        assert!(report_g5
            .unlock_instructions
            .iter()
            .any(|s| s.contains("Advanced -> Performance Options")));
    }
}
