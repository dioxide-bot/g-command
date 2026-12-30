//! Deterministic mock hardware suite simulating a Dell G15 5530 (Intel Core i7-13650HX +
//! NVIDIA GeForce RTX 4060 Laptop GPU, AlienFX V4 PID `0x0551` 4-zone RGB, USTT thermal table).
//!
//! Used by Linux unit/integration tests, `--mock` CLI mode, and non-Dell UI Demo Mode.

use std::sync::RwLock;

use crate::error::{CoreError, CoreResult};
use crate::safety::{
    clamp_fan_boost, clamp_gpu_oc, clamp_rgb_brightness, clamp_tcc_offset, effective_gpu_limits,
};
use crate::traits::{
    GameWatcher, HardwareBackend, OverclockController, RgbController, ThermalController,
};
use crate::types::{
    default_bios_unlock_instructions, AwccConflictReport, AwccServiceStatus, BiosOcReport,
    BiosOcStatus, FanInfo, FanRole, GpuCapabilities, GpuMetrics, GpuOcConfig, GpuOcLimits,
    MemoryOcStatus, PowerBoostMode, PowerPlanPreset, RgbColor, RgbDeviceCapabilities, RgbEffect,
    RgbHardwareKind, RgbState, RgbZoneConfig, TccConfig, ThermalCapabilities, ThermalMode,
    ThermalSensorInfo, ThermalTableKind, ThermalTelemetry,
};

#[derive(Debug, Clone)]
struct MockInternalState {
    tick: u64,
    on_ac_power: bool,
    active_mode: ThermalMode,
    g_mode_active: bool,
    full_speed_active: bool,
    cpu_fan_boost: u8,
    gpu_fan_boost: u8,
    tcc_offset_c: u8,
    bios_oc_status: BiosOcStatus,
    gpu_oc: GpuOcConfig,
    gpu_limits: GpuOcLimits,
    power_plan: PowerPlanPreset,
    cpu_boost_mode: PowerBoostMode,
    rgb_state: RgbState,
    last_rgb_frame: Vec<RgbColor>,
    last_probed_zone: Option<(u8, RgbColor)>,
    awcc_conflict_active: bool,
    running_processes: Vec<String>,
}

impl Default for MockInternalState {
    fn default() -> Self {
        let gpu_limits = effective_gpu_limits(Some((-250, 250)), Some((-500, 1000)));
        Self {
            tick: 0,
            on_ac_power: true,
            active_mode: ThermalMode::Balanced,
            g_mode_active: false,
            full_speed_active: false,
            cpu_fan_boost: 0,
            gpu_fan_boost: 0,
            tcc_offset_c: 0,
            bios_oc_status: BiosOcStatus::Enabled,
            gpu_oc: GpuOcConfig::stock(),
            gpu_limits,
            power_plan: PowerPlanPreset::Balanced,
            cpu_boost_mode: PowerBoostMode::EfficientAggressive,
            rgb_state: RgbState::default(),
            last_rgb_frame: vec![RgbColor::CYAN; 4],
            last_probed_zone: None,
            awcc_conflict_active: false,
            running_processes: vec!["explorer.exe".to_string(), "dwm.exe".to_string()],
        }
    }
}

/// Thread-safe simulated Dell G15 5530 + RTX 4060 hardware backend.
#[derive(Debug)]
pub struct MockHardwareSuite {
    device_model: String,
    bios_version: String,
    state: RwLock<MockInternalState>,
}

impl Default for MockHardwareSuite {
    fn default() -> Self {
        Self::new()
    }
}

impl MockHardwareSuite {
    /// Create a simulated Dell G15 5530 (RTX 4060, AlienFX V4 `0x187C:0x0551`, USTT).
    pub fn new() -> Self {
        Self {
            device_model: "Dell G15 5530".to_string(),
            bios_version: "1.18.0".to_string(),
            state: RwLock::new(MockInternalState::default()),
        }
    }

    fn read_state(&self) -> CoreResult<std::sync::RwLockReadGuard<'_, MockInternalState>> {
        self.state
            .read()
            .map_err(|_| CoreError::Internal("mock state lock poisoned".to_string()))
    }

    fn write_state(&self) -> CoreResult<std::sync::RwLockWriteGuard<'_, MockInternalState>> {
        self.state
            .write()
            .map_err(|_| CoreError::Internal("mock state lock poisoned".to_string()))
    }

    /// Simulate AWCC 5.x/6.x service & process conflicts for testing/demo banners.
    pub fn set_awcc_conflict(&self, active: bool) -> CoreResult<()> {
        self.write_state()?.awcc_conflict_active = active;
        Ok(())
    }

    /// Simulate BIOS Overclocking Feature status (`Enabled`, `LockedInBios`, etc.).
    pub fn set_bios_oc_status(&self, status: BiosOcStatus) -> CoreResult<()> {
        self.write_state()?.bios_oc_status = status;
        Ok(())
    }

    /// Simulate AC adapter plugged in (`true`) vs DC battery (`false`, triggers Optimus D3cold).
    pub fn set_ac_power(&self, on_ac: bool) -> CoreResult<()> {
        self.write_state()?.on_ac_power = on_ac;
        Ok(())
    }

    /// Replace the list of simulated running processes (e.g., inject `"VALORANT-Win64-Shipping.exe"`).
    pub fn set_running_processes(&self, processes: Vec<String>) -> CoreResult<()> {
        self.write_state()?.running_processes = processes;
        Ok(())
    }

    /// Inspect current simulated RGB state.
    pub fn current_rgb_state(&self) -> CoreResult<RgbState> {
        Ok(self.read_state()?.rgb_state.clone())
    }

    /// Inspect the last RGB color frame pushed via [`RgbController::apply_frame`].
    pub fn last_rgb_frame(&self) -> CoreResult<Vec<RgbColor>> {
        Ok(self.read_state()?.last_rgb_frame.clone())
    }

    /// Inspect the last zone probed via [`RgbController::probe_zone`].
    pub fn last_probed_zone(&self) -> CoreResult<Option<(u8, RgbColor)>> {
        Ok(self.read_state()?.last_probed_zone)
    }

    fn compute_physics(state: &MockInternalState) -> MockPhysics {
        // Deterministic subtle wave (-1.0..+1.0°C, -30..+30 RPM) for live telemetry animation.
        let wave_phase = (state.tick % 8) as f32;
        let temp_ripple = ((wave_phase / 8.0) * std::f32::consts::TAU).sin();
        let rpm_ripple = (temp_ripple * 35.0).round() as i32;

        let (base_cpu_c, base_gpu_c, base_cpu_pct, base_gpu_pct, base_gpu_w, base_core_mhz) =
            if state.g_mode_active || state.active_mode == ThermalMode::GMode {
                // G-Mode: maximum cooling (~98-100% fans), raised PL1/PL2 + GPU TGP
                (76.0, 68.0, 98u8, 100u8, 115.0, 2490u32)
            } else if state.full_speed_active || state.active_mode == ThermalMode::FullSpeed {
                // Full Speed: 100% fans without G-Mode extra wattage -> coolest temps
                (67.0, 60.0, 100, 100, 92.0, 2340)
            } else {
                match state.active_mode {
                    ThermalMode::BalancedPerformance => (78.0, 72.0, 72, 74, 102.0, 2415),
                    ThermalMode::Balanced => (71.0, 65.0, 52, 54, 85.0, 2280),
                    ThermalMode::Cool => (65.0, 61.0, 68, 70, 78.0, 2205),
                    ThermalMode::Quiet => (74.0, 69.0, 32, 34, 60.0, 1980),
                    ThermalMode::BatterySaver => (56.0, 50.0, 24, 24, 42.0, 1650),
                    ThermalMode::Custom => {
                        let avg_boost = ((u16::from(state.cpu_fan_boost)
                            + u16::from(state.gpu_fan_boost))
                            / 2) as f32;
                        let cooling_delta = (avg_boost - 50.0) * 0.22;
                        (
                            (73.0 - cooling_delta).clamp(52.0, 92.0),
                            (67.0 - cooling_delta).clamp(48.0, 86.0),
                            state.cpu_fan_boost.max(20),
                            state.gpu_fan_boost.max(20),
                            88.0,
                            2310,
                        )
                    }
                    ThermalMode::GMode | ThermalMode::FullSpeed => unreachable!(),
                }
            };

        // Positive GPU OC adds clock speed, slight thermal delta, and power draw.
        let core_oc = state.gpu_oc.core_offset_mhz;
        let mem_oc = state.gpu_oc.mem_offset_mhz;
        let oc_temp_delta = (core_oc.max(0) as f32) * 0.025 + (mem_oc.max(0) as f32) * 0.006;
        let oc_power_delta = (core_oc.max(0) as f32) * 0.05 + (mem_oc.max(0) as f32) * 0.012;

        // Enforce CPU TCC cap (`100 - tcc_offset_c`).
        let tcc_cap = (100u8.saturating_sub(state.tcc_offset_c)) as f32;
        let cpu_temp_c = (base_cpu_c + temp_ripple).min(tcc_cap).max(38.0);
        let gpu_temp_c = (base_gpu_c + oc_temp_delta + temp_ripple * 0.8).clamp(35.0, 94.0);
        let ambient_temp_c = (38.0 + (cpu_temp_c - 60.0) * 0.15).clamp(32.0, 54.0);

        let cpu_min = 1800u32;
        let cpu_max = 5200u32;
        let gpu_min = 1800u32;
        let gpu_max = 5400u32;

        let calc_rpm = |min: u32, max: u32, pct: u8| -> u32 {
            let span = max - min;
            let raw = min as i32 + ((span as u64 * u64::from(pct)) / 100) as i32 + rpm_ripple;
            raw.clamp(min as i32, (max + 150) as i32) as u32
        };

        let cpu_fan_rpm = calc_rpm(cpu_min, cpu_max, base_cpu_pct);
        let gpu_fan_rpm = calc_rpm(gpu_min, gpu_max, base_gpu_pct);

        let gpu_core_clock_mhz = (base_core_mhz as i32 + core_oc).max(600) as u32;
        let gpu_mem_clock_mhz = (8000i32 + mem_oc).max(4000) as u32;
        let gpu_power_watts = (base_gpu_w + oc_power_delta).clamp(15.0, 140.0);

        MockPhysics {
            cpu_temp_c,
            gpu_temp_c,
            ambient_temp_c,
            cpu_fan_rpm,
            gpu_fan_rpm,
            cpu_fan_percent: base_cpu_pct,
            gpu_fan_percent: base_gpu_pct,
            gpu_core_clock_mhz,
            gpu_mem_clock_mhz,
            gpu_power_watts,
        }
    }
}

struct MockPhysics {
    cpu_temp_c: f32,
    gpu_temp_c: f32,
    ambient_temp_c: f32,
    cpu_fan_rpm: u32,
    gpu_fan_rpm: u32,
    cpu_fan_percent: u8,
    gpu_fan_percent: u8,
    gpu_core_clock_mhz: u32,
    gpu_mem_clock_mhz: u32,
    gpu_power_watts: f32,
}

impl ThermalController for MockHardwareSuite {
    fn probe_capabilities(&self) -> CoreResult<ThermalCapabilities> {
        Ok(ThermalCapabilities {
            supported: true,
            table_kind: ThermalTableKind::Ustt,
            supported_modes: vec![
                ThermalMode::Balanced,
                ThermalMode::BalancedPerformance,
                ThermalMode::Cool,
                ThermalMode::Quiet,
                ThermalMode::FullSpeed,
                ThermalMode::BatterySaver,
                ThermalMode::GMode,
                ThermalMode::Custom,
            ],
            supports_g_mode: true,
            supports_full_speed: true,
            supports_manual_fan_boost: true,
            supports_tcc_offset: true,
            tcc_max_temp_c: Some(100),
            tcc_max_offset_c: Some(15),
            supports_memory_oc: false,
            fan_count: 2,
            sensor_count: 3,
        })
    }

    fn read_telemetry(&self) -> CoreResult<ThermalTelemetry> {
        let mut state = self.write_state()?;
        state.tick = state.tick.wrapping_add(1);
        let p = Self::compute_physics(&state);

        let fans = vec![
            FanInfo {
                id: 0x32,
                name: "CPU Fan".to_string(),
                role: FanRole::Cpu,
                rpm: p.cpu_fan_rpm,
                percent: p.cpu_fan_percent,
                min_rpm: 1800,
                max_rpm: 5200.max(p.cpu_fan_rpm),
                boost_percent: state.cpu_fan_boost,
                sensor_ids: vec![0x01],
            },
            FanInfo {
                id: 0x33,
                name: "GPU Fan".to_string(),
                role: FanRole::Gpu,
                rpm: p.gpu_fan_rpm,
                percent: p.gpu_fan_percent,
                min_rpm: 1800,
                max_rpm: 5400.max(p.gpu_fan_rpm),
                boost_percent: state.gpu_fan_boost,
                sensor_ids: vec![0x06],
            },
        ];

        // Mirror real Dell G15 5530 quirk: WMI sensor 0x06 returns invalid 0 -> None,
        // while NVAPI provides the authoritative GPU temperature.
        let sensors = vec![
            ThermalSensorInfo {
                id: 0x01,
                name: "CPU".to_string(),
                temp_c: Some(p.cpu_temp_c),
            },
            ThermalSensorInfo {
                id: 0x03,
                name: "Chassis / Ambient".to_string(),
                temp_c: Some(p.ambient_temp_c),
            },
            ThermalSensorInfo {
                id: 0x06,
                name: "GPU (WMI)".to_string(),
                temp_c: None,
            },
        ];

        Ok(ThermalTelemetry {
            cpu_temp_c: Some(p.cpu_temp_c),
            gpu_temp_c_wmi: None,
            ambient_temp_c: Some(p.ambient_temp_c),
            sensors,
            fans,
            active_mode: state.active_mode,
            g_mode_active: state.g_mode_active,
            full_speed_active: state.full_speed_active,
            tcc_offset_c: Some(state.tcc_offset_c),
        })
    }

    fn set_thermal_mode(&self, mode: ThermalMode) -> CoreResult<()> {
        let mut state = self.write_state()?;
        state.active_mode = mode;
        state.g_mode_active = mode == ThermalMode::GMode;
        state.full_speed_active = mode == ThermalMode::FullSpeed;
        if mode != ThermalMode::Custom {
            state.cpu_fan_boost = 0;
            state.gpu_fan_boost = 0;
        }
        Ok(())
    }

    fn set_g_mode(&self, enabled: bool) -> CoreResult<()> {
        let mut state = self.write_state()?;
        if enabled {
            state.g_mode_active = true;
            state.full_speed_active = false;
            state.active_mode = ThermalMode::GMode;
        } else {
            state.g_mode_active = false;
            if state.active_mode == ThermalMode::GMode {
                // Per HARDWARE_SPEC.md §1.5: exiting G-Mode restores Balanced (0xA0).
                state.active_mode = ThermalMode::Balanced;
            }
        }
        Ok(())
    }

    fn set_full_speed(&self, enabled: bool) -> CoreResult<()> {
        let mut state = self.write_state()?;
        if enabled {
            state.g_mode_active = false;
            state.full_speed_active = true;
            state.active_mode = ThermalMode::FullSpeed;
        } else {
            state.full_speed_active = false;
            if state.active_mode == ThermalMode::FullSpeed {
                state.active_mode = ThermalMode::Balanced;
            }
        }
        Ok(())
    }

    fn set_fan_boost(&self, fan_id: u8, boost_percent: u8) -> CoreResult<()> {
        let clamped = clamp_fan_boost(boost_percent);
        let mut state = self.write_state()?;
        state.g_mode_active = false;
        state.full_speed_active = false;
        state.active_mode = ThermalMode::Custom;
        match fan_id {
            0x32 | 0 => state.cpu_fan_boost = clamped,
            0x33 | 1 => state.gpu_fan_boost = clamped,
            other => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown mock fan id 0x{other:02X}"
                )))
            }
        }
        Ok(())
    }

    fn get_tcc_config(&self) -> CoreResult<TccConfig> {
        let state = self.read_state()?;
        Ok(TccConfig {
            supported: true,
            max_tcc_c: 100,
            max_offset_c: 15,
            current_offset_c: state.tcc_offset_c,
        })
    }

    fn set_tcc_offset(&self, offset_c: u8) -> CoreResult<()> {
        let clamped = clamp_tcc_offset(offset_c, Some(15));
        self.write_state()?.tcc_offset_c = clamped;
        Ok(())
    }

    fn get_memory_oc_status(&self) -> CoreResult<MemoryOcStatus> {
        Ok(MemoryOcStatus {
            supported: false,
            current_xmp_profile: 0,
        })
    }

    fn detect_awcc_conflicts(&self) -> AwccConflictReport {
        let active = self
            .read_state()
            .map(|s| s.awcc_conflict_active)
            .unwrap_or(false);

        if active {
            AwccConflictReport {
                has_conflict: true,
                running_services: vec!["AWCCService".to_string(), "DellTechHub".to_string()],
                installed_services: vec![
                    AwccServiceStatus {
                        name: "AWCCService".to_string(),
                        installed: true,
                        running: true,
                    },
                    AwccServiceStatus {
                        name: "DellTechHub".to_string(),
                        installed: true,
                        running: true,
                    },
                ],
                running_processes: vec![
                    "AWCC.Background.Server.exe".to_string(),
                    "AlienFXSubAgent.exe".to_string(),
                ],
                summary:
                    "Alienware Command Center services are running and may override fan profiles and keyboard RGB."
                        .to_string(),
            }
        } else {
            AwccConflictReport {
                has_conflict: false,
                running_services: Vec::new(),
                installed_services: Vec::new(),
                running_processes: Vec::new(),
                summary: "No conflicting Alienware Command Center services detected.".to_string(),
            }
        }
    }
}

impl RgbController for MockHardwareSuite {
    fn probe_device(&self) -> CoreResult<RgbDeviceCapabilities> {
        Ok(RgbDeviceCapabilities {
            hardware_kind: RgbHardwareKind::AlienFxV4,
            protocol_name: "AlienFX V4 (4-Zone STM32, PID 0x0551)".to_string(),
            vid: Some(0x187C),
            pid: Some(0x0551),
            zone_count: 4,
            supports_per_key: false,
            supports_hardware_effects: true,
            supports_flash_save: true,
            skip_wait_for_busy: true,
            default_zone_ids: [8, 9, 10, 11],
        })
    }

    fn apply_frame(
        &self,
        colors: &[RgbColor],
        brightness: u8,
        zone_config: &RgbZoneConfig,
    ) -> CoreResult<()> {
        let mut state = self.write_state()?;
        let clamped_b = clamp_rgb_brightness(brightness);
        state.rgb_state.brightness = clamped_b;
        state.rgb_state.enabled = clamped_b > 0 && !colors.is_empty();
        state.rgb_state.zone_config = zone_config.clone();
        state.last_rgb_frame = if colors.len() == 1 {
            vec![colors[0]; 4]
        } else {
            colors.to_vec()
        };
        Ok(())
    }

    fn set_brightness(&self, brightness: u8, zone_config: &RgbZoneConfig) -> CoreResult<()> {
        let mut state = self.write_state()?;
        let clamped_b = clamp_rgb_brightness(brightness);
        state.rgb_state.brightness = clamped_b;
        state.rgb_state.enabled = clamped_b > 0;
        state.rgb_state.zone_config = zone_config.clone();
        Ok(())
    }

    fn apply_state(&self, rgb_state: &RgbState) -> CoreResult<()> {
        let mut state = self.write_state()?;
        let mut next = rgb_state.clone();
        next.brightness = clamp_rgb_brightness(next.brightness);
        if let RgbEffect::Static { zones } = &next.effect {
            state.last_rgb_frame = if zones.len() == 1 {
                vec![zones[0]; 4]
            } else {
                zones.clone()
            };
        } else if matches!(next.effect, RgbEffect::Off) || !next.enabled {
            state.last_rgb_frame = vec![RgbColor::OFF; 4];
        }
        state.rgb_state = next;
        Ok(())
    }

    fn turn_off(&self, zone_config: &RgbZoneConfig) -> CoreResult<()> {
        let mut state = self.write_state()?;
        state.rgb_state.enabled = false;
        state.rgb_state.brightness = 0;
        state.rgb_state.effect = RgbEffect::Off;
        state.rgb_state.zone_config = zone_config.clone();
        state.last_rgb_frame = vec![RgbColor::OFF; 4];
        Ok(())
    }

    fn probe_zone(&self, zone_id: u8, color: RgbColor) -> CoreResult<()> {
        let mut state = self.write_state()?;
        state.last_probed_zone = Some((zone_id, color));
        Ok(())
    }
}

impl OverclockController for MockHardwareSuite {
    fn probe_gpu(&self) -> CoreResult<GpuCapabilities> {
        let state = self.read_state()?;
        Ok(GpuCapabilities {
            gpu_name: Some("NVIDIA GeForce RTX 4060 Laptop GPU".to_string()),
            nvapi_available: true,
            supports_oc: true,
            limits: state.gpu_limits,
        })
    }

    fn read_gpu_metrics(&self, on_ac_power: bool, game_active: bool) -> CoreResult<GpuMetrics> {
        let state = self.read_state()?;
        // Optimus battery guard: keep dGPU in D3cold on DC battery when no game is running.
        if !on_ac_power && !game_active {
            return Ok(GpuMetrics {
                gpu_temp_c: None,
                core_clock_mhz: None,
                mem_clock_mhz: None,
                core_utilization_percent: None,
                mem_utilization_percent: None,
                power_draw_watts: None,
                core_offset_mhz: state.gpu_oc.core_offset_mhz,
                mem_offset_mhz: state.gpu_oc.mem_offset_mhz,
                sleeping_d3cold: true,
            });
        }

        let p = Self::compute_physics(&state);
        Ok(GpuMetrics {
            gpu_temp_c: Some(p.gpu_temp_c),
            core_clock_mhz: Some(p.gpu_core_clock_mhz),
            mem_clock_mhz: Some(p.gpu_mem_clock_mhz),
            core_utilization_percent: Some(if game_active { 92 } else { 34 }),
            mem_utilization_percent: Some(if game_active { 68 } else { 22 }),
            power_draw_watts: Some(p.gpu_power_watts),
            core_offset_mhz: state.gpu_oc.core_offset_mhz,
            mem_offset_mhz: state.gpu_oc.mem_offset_mhz,
            sleeping_d3cold: false,
        })
    }

    fn apply_gpu_oc(&self, config: GpuOcConfig) -> CoreResult<GpuOcConfig> {
        let mut state = self.write_state()?;
        let clamped = clamp_gpu_oc(config, Some(&state.gpu_limits));
        state.gpu_oc = clamped;
        Ok(clamped)
    }

    fn reset_gpu_oc(&self) -> CoreResult<()> {
        self.write_state()?.gpu_oc = GpuOcConfig::stock();
        Ok(())
    }

    fn get_bios_oc_report(&self) -> CoreResult<BiosOcReport> {
        let state = self.read_state()?;
        Ok(BiosOcReport {
            status: state.bios_oc_status,
            tcc: TccConfig {
                supported: true,
                max_tcc_c: 100,
                max_offset_c: 15,
                current_offset_c: state.tcc_offset_c,
            },
            memory_oc: MemoryOcStatus {
                supported: false,
                current_xmp_profile: 0,
            },
            dcim_sysman_available: false,
            unlock_instructions: default_bios_unlock_instructions(),
        })
    }

    fn get_power_plan(&self) -> CoreResult<PowerPlanPreset> {
        Ok(self.read_state()?.power_plan)
    }

    fn set_power_plan(&self, plan: PowerPlanPreset) -> CoreResult<()> {
        self.write_state()?.power_plan = plan;
        Ok(())
    }

    fn get_cpu_boost_mode(&self) -> CoreResult<PowerBoostMode> {
        Ok(self.read_state()?.cpu_boost_mode)
    }

    fn set_cpu_boost_mode(&self, mode: PowerBoostMode) -> CoreResult<()> {
        self.write_state()?.cpu_boost_mode = mode;
        Ok(())
    }
}

impl GameWatcher for MockHardwareSuite {
    fn running_process_names(&self) -> CoreResult<Vec<String>> {
        Ok(self.read_state()?.running_processes.clone())
    }
}

impl HardwareBackend for MockHardwareSuite {
    fn is_mock(&self) -> bool {
        true
    }

    fn device_model(&self) -> String {
        self.device_model.clone()
    }

    fn bios_version(&self) -> String {
        self.bios_version.clone()
    }

    fn is_on_ac_power(&self) -> bool {
        self.read_state().map(|s| s.on_ac_power).unwrap_or(true)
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
        self
    }
}
