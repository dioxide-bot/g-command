//! Hardware abstraction traits shared across `gcommand-wmi`, `gcommand-rgb`,
//! `gcommand-oc`, `gcommand-profiles`, `gcommand-cli`, `src-tauri`, and `MockHardwareSuite`.
//!
//! All traits are `Send + Sync` so they can be shared safely across background daemon
//! threads, Tokio tasks, and Tauri IPC command handlers.

use crate::error::CoreResult;
use crate::types::{
    current_timestamp_ms, AwccConflictReport, BiosOcReport, FanRole, GameProfile, GpuCapabilities,
    GpuMetrics, GpuOcConfig, HardwareCapabilities, MemoryOcStatus, PowerBoostMode, PowerPlanPreset,
    RgbColor, RgbDeviceCapabilities, RgbState, RgbZoneConfig, TccConfig, TelemetrySnapshot,
    ThermalCapabilities, ThermalMode, ThermalTelemetry,
};

/// Dell AWCC ACPI-WMI thermal, fan, G-Mode, TCC, and AWCC conflict controller (`gcommand-wmi`).
pub trait ThermalController: Send + Sync {
    /// Probe AWCC WMI availability, thermal table (USTT vs Legacy), fans, sensors, and TCC/XMP.
    fn probe_capabilities(&self) -> CoreResult<ThermalCapabilities>;

    /// Read live WMI temperatures, fan RPMs/percentages, active thermal profile, and G-Mode state.
    fn read_telemetry(&self) -> CoreResult<ThermalTelemetry>;

    /// Activate a Dell AWCC thermal mode (properly clears G-Mode when leaving `0xAB`).
    fn set_thermal_mode(&self, mode: ThermalMode) -> CoreResult<()>;

    /// Enable or disable G-Mode / Game Shift (`0xAB` + `GameShiftStatus 0x25` read-before-toggle).
    fn set_g_mode(&self, enabled: bool) -> CoreResult<()>;

    /// Enable or disable Full Speed Fans (uses `0xA4`/`0x99` when enumerated, or `Custom 0x00` + `100%` fallback).
    fn set_full_speed(&self, enabled: bool) -> CoreResult<()>;

    /// Set manual fan boost (`0..=100`%) for a specific fan ID (`0x31..=0x63`).
    fn set_fan_boost(&self, fan_id: u8, boost_percent: u8) -> CoreResult<()>;

    /// Read current CPU TCC Activation Offset configuration (`TccControl 0x1E`).
    fn get_tcc_config(&self) -> CoreResult<TccConfig>;

    /// Set CPU TCC Activation Offset (`0..=15`°C, clamped to BIOS `maxOffset`).
    fn set_tcc_offset(&self, offset_c: u8) -> CoreResult<()>;

    /// Read BIOS Memory XMP OC status (`MemoryOCControl 0x17`).
    fn get_memory_oc_status(&self) -> CoreResult<MemoryOcStatus>;

    /// Read-only scan of Windows SCM & running processes for conflicting AWCC 5.x/6.x services.
    fn detect_awcc_conflicts(&self) -> AwccConflictReport;
}

/// AlienFX V4 (4-zone) & Darfon V5 (per-key) USB HID RGB lighting controller (`gcommand-rgb`).
pub trait RgbController: Send + Sync {
    /// Detect supported USB HID RGB keyboard (or graceful `SingleColorEc` / `None` fallback).
    fn probe_device(&self) -> CoreResult<RgbDeviceCapabilities>;

    /// Send an immediate RGB color frame (`1` color for all zones, `4` colors for 4-zone, or per-key).
    fn apply_frame(
        &self,
        colors: &[RgbColor],
        brightness: u8,
        zone_config: &RgbZoneConfig,
    ) -> CoreResult<()>;

    /// Update logical brightness (`0..=100`, automatically inverted to `100 - b` on AlienFX V4).
    fn set_brightness(&self, brightness: u8, zone_config: &RgbZoneConfig) -> CoreResult<()>;

    /// Apply a full [`RgbState`] (including hardware effects or initial static frame).
    fn apply_state(&self, state: &RgbState) -> CoreResult<()>;

    /// Turn keyboard lighting off cleanly (`brightness = 0` / dimming `0x64`).
    fn turn_off(&self, zone_config: &RgbZoneConfig) -> CoreResult<()>;

    /// Light up a single raw zone ID (`0..=15`) with `color` for interactive Zone Probe verification.
    fn probe_zone(&self, zone_id: u8, color: RgbColor) -> CoreResult<()>;
}

/// Vanguard-safe NVIDIA NVAPI GPU overclocking, BIOS OC advisor, and Windows Power controller (`gcommand-oc`).
pub trait OverclockController: Send + Sync {
    /// Probe NVIDIA GPU model, `nvapi64.dll` availability, and driver-enforced P-States 2.0 limits.
    fn probe_gpu(&self) -> CoreResult<GpuCapabilities>;

    /// Read live GPU temperature, clocks, utilization, and power draw.
    ///
    /// When `on_ac_power == false && !game_active`, implementations SHOULD avoid waking an
    /// Optimus dGPU out of `D3cold` and return `GpuMetrics { sleeping_d3cold: true, .. }`.
    fn read_gpu_metrics(&self, on_ac_power: bool, game_active: bool) -> CoreResult<GpuMetrics>;

    /// Apply clamped GPU Core (`domain 0`) and Memory (`domain 4`) P0 clock offsets.
    /// Returns the actual clamped offsets applied.
    fn apply_gpu_oc(&self, config: GpuOcConfig) -> CoreResult<GpuOcConfig>;

    /// Instant panic reset of GPU Core and Memory offsets back to `0 / 0` MHz stock.
    fn reset_gpu_oc(&self) -> CoreResult<()>;

    /// Inspect Dell BIOS Overclocking Feature, TCC, Memory OC, and F2 unlock instructions.
    fn get_bios_oc_report(&self) -> CoreResult<BiosOcReport>;

    /// Read the active Windows Power Scheme preset.
    fn get_power_plan(&self) -> CoreResult<PowerPlanPreset>;

    /// Switch the active Windows Power Scheme (`PowrProf.dll`).
    fn set_power_plan(&self, plan: PowerPlanPreset) -> CoreResult<()>;

    /// Read current Windows `PERFBOOSTMODE` CPU boost mode on the active scheme.
    fn get_cpu_boost_mode(&self) -> CoreResult<PowerBoostMode>;

    /// Set Windows `PERFBOOSTMODE` (works universally on S0ix Modern Standby Dell G15/G16).
    fn set_cpu_boost_mode(&self, mode: PowerBoostMode) -> CoreResult<()>;
}

/// Anti-cheat-safe read-only process enumerator (`CreateToolhelp32Snapshot`, zero `OpenProcess`).
pub trait GameWatcher: Send + Sync {
    /// Return executable base names (e.g., `"VALORANT-Win64-Shipping.exe"`, `"cs2.exe"`).
    fn running_process_names(&self) -> CoreResult<Vec<String>>;

    /// Find the first enabled [`GameProfile`] matching any currently running process (case-insensitive).
    fn find_matching_profile<'a>(
        &self,
        profiles: &'a [GameProfile],
    ) -> CoreResult<Option<(&'a GameProfile, String)>> {
        let running = self.running_process_names()?;
        for profile in profiles {
            if !profile.enabled || profile.executables.is_empty() {
                continue;
            }
            for target_exe in &profile.executables {
                if let Some(matched) = running
                    .iter()
                    .find(|proc_name| proc_name.eq_ignore_ascii_case(target_exe))
                {
                    return Ok(Some((profile, matched.clone())));
                }
            }
        }
        Ok(None)
    }
}

/// Unified hardware facade aggregating all subsystems (live Windows backends or `MockHardwareSuite`).
pub trait HardwareBackend: Send + Sync {
    fn is_mock(&self) -> bool;
    fn device_model(&self) -> String;
    fn bios_version(&self) -> String;
    fn is_on_ac_power(&self) -> bool;

    fn thermal(&self) -> &dyn ThermalController;
    fn rgb(&self) -> &dyn RgbController;
    fn overclock(&self) -> &dyn OverclockController;
    fn game_watcher(&self) -> &dyn GameWatcher;

    /// Probe all hardware subsystems into a unified [`HardwareCapabilities`] summary.
    fn probe_hardware(&self) -> CoreResult<HardwareCapabilities> {
        let thermal = self.thermal().probe_capabilities().unwrap_or_default();
        let rgb = self.rgb().probe_device().unwrap_or_default();
        let gpu = self.overclock().probe_gpu().unwrap_or_default();
        let mut bios_oc = self.overclock().get_bios_oc_report().unwrap_or_default();
        if let Ok(tcc) = self.thermal().get_tcc_config() {
            bios_oc.tcc = tcc;
        }
        if let Ok(mem_oc) = self.thermal().get_memory_oc_status() {
            bios_oc.memory_oc = mem_oc;
        }
        let awcc_conflicts = self.thermal().detect_awcc_conflicts();

        Ok(HardwareCapabilities {
            is_mock: self.is_mock(),
            device_model: self.device_model(),
            bios_version: self.bios_version(),
            thermal,
            rgb,
            gpu,
            bios_oc,
            awcc_conflicts,
        })
    }

    /// Assemble a full [`TelemetrySnapshot`] combining WMI thermal data and NVAPI GPU metrics.
    ///
    /// Automatically prefers NVAPI GPU temperature over WMI sensor `0x06` (per `HARDWARE_SPEC.md` §1.3).
    fn read_snapshot(
        &self,
        active_profile_id: Option<String>,
        detected_game: Option<String>,
    ) -> CoreResult<TelemetrySnapshot> {
        let on_ac = self.is_on_ac_power();
        let game_active = detected_game.is_some();

        let thermal = self.thermal().read_telemetry()?;
        let gpu = self
            .overclock()
            .read_gpu_metrics(on_ac, game_active)
            .unwrap_or_default();

        let cpu_fan = thermal.fans.iter().find(|f| f.role == FanRole::Cpu);
        let gpu_fan = thermal.fans.iter().find(|f| f.role == FanRole::Gpu);

        // Prefer NVAPI GPU temperature (solves Dell G15 WMI sensor 0x06 == 0 quirk).
        let gpu_temp_c = gpu.gpu_temp_c.or(thermal.gpu_temp_c_wmi);

        Ok(TelemetrySnapshot {
            timestamp_ms: current_timestamp_ms(),
            cpu_temp_c: thermal.cpu_temp_c,
            gpu_temp_c,
            ambient_temp_c: thermal.ambient_temp_c,
            cpu_fan_rpm: cpu_fan.map(|f| f.rpm),
            gpu_fan_rpm: gpu_fan.map(|f| f.rpm),
            cpu_fan_percent: cpu_fan.map(|f| f.percent),
            gpu_fan_percent: gpu_fan.map(|f| f.percent),
            fans: thermal.fans,
            active_mode: thermal.active_mode,
            g_mode_active: thermal.g_mode_active,
            full_speed_active: thermal.full_speed_active,
            tcc_offset_c: thermal.tcc_offset_c,
            gpu_core_clock_mhz: gpu.core_clock_mhz,
            gpu_mem_clock_mhz: gpu.mem_clock_mhz,
            gpu_utilization_percent: gpu.core_utilization_percent,
            gpu_power_watts: gpu.power_draw_watts,
            gpu_core_offset_mhz: gpu.core_offset_mhz,
            gpu_mem_offset_mhz: gpu.mem_offset_mhz,
            dgpu_sleeping: gpu.sleeping_d3cold,
            on_ac_power: on_ac,
            active_profile_id,
            detected_game,
        })
    }

    /// Safe recovery routine called on exit, sleep/shutdown, or dirty-shutdown recovery:
    /// resets GPU OC to `0 / 0` stock and restores `Balanced` cooling mode.
    fn emergency_safe_reset(&self) -> CoreResult<()> {
        let mut first_err: Option<CoreError> = None;

        if let Err(e) = self.overclock().reset_gpu_oc() {
            first_err.get_or_insert(e);
        }
        if let Err(e) = self.thermal().set_g_mode(false) {
            first_err.get_or_insert(e);
        }
        if let Err(e) = self.thermal().set_thermal_mode(ThermalMode::Balanced) {
            first_err.get_or_insert(e);
        }

        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

use crate::error::CoreError;
