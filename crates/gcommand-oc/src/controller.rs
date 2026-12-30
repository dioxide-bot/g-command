//! Unified Vanguard-safe overclocking, BIOS advisor, and Windows Power Plan controller.
//!
//! [`SystemOverclockController`] implements [`gcommand_core::traits::OverclockController`]
//! and integrates:
//! - Dynamic NVIDIA NVAPI P-States 2.0 v2 clock offset control & Optimus D3cold battery guard
//! - Driver-range ∩ hard-clamp safety intersection (`[-300, +200]` core, `[-500, +600]` mem)
//! - 15-second confirmation watchdog (`preview_gpu_oc` / `confirm_gpu_oc` / `poll_confirmation`)
//! - Startup `oc_active.lock` dirty-shutdown crash recovery (automatic `0 / 0` MHz reset)
//! - Sustained over-temperature thermal auto-revert (`evaluate_thermal_guard`)
//! - RAII `Drop` safety net forcing stock `0 / 0` MHz reset on shutdown/unwind

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use gcommand_core::error::{CoreError, CoreResult};
use gcommand_core::safety::{
    clamp_gpu_oc, effective_gpu_limits, DirtyLockPayload, DirtyShutdownLock, OcPollResult,
    ThermalGuardAction,
};
use gcommand_core::traits::OverclockController;
use gcommand_core::types::{
    BiosOcReport, GpuCapabilities, GpuMetrics, GpuOcConfig, GpuOcLimits, OcPendingState,
    PowerBoostMode, PowerPlanPreset, SafetyAlert,
};

use crate::bios_advisor::{BiosOcAdvisor, BiosProbeInput};
use crate::nvapi_ffi::{detect_nvapi_backend, NvApiBackend};
use crate::power_plan::{detect_power_backend, PowerBackend};
use crate::watchdog::OcSafetyWatchdog;

/// Production & unit-testable implementation of [`OverclockController`].
pub struct SystemOverclockController {
    nvapi: Box<dyn NvApiBackend>,
    power: Box<dyn PowerBackend>,
    bios_input: Mutex<BiosProbeInput>,
    watchdog: Mutex<OcSafetyWatchdog>,
    cached_limits: Mutex<Option<GpuOcLimits>>,
    pause_nvapi_on_battery: AtomicBool,
}

impl SystemOverclockController {
    /// Auto-detect platform backends (`System32\nvapi64.dll` + `PowrProf.dll` on Windows,
    /// graceful unavailable fallbacks on Linux) using the default `oc_active.lock` path.
    pub fn detect(bios_input: BiosProbeInput) -> Self {
        Self::new(
            detect_nvapi_backend(),
            detect_power_backend(),
            bios_input,
            DirtyShutdownLock::default_path(),
        )
    }

    /// Construct a controller with explicit injected backends and lockfile path.
    ///
    /// Immediately checks for a stale `oc_active.lock` from a prior crash/BSOD/TDR:
    /// if found, forces an immediate stock `0 / 0` MHz reset via NVAPI and records a
    /// [`gcommand_core::types::SafetyAlertKind::DirtyShutdownReset`] alert.
    pub fn new(
        nvapi: Box<dyn NvApiBackend>,
        power: Box<dyn PowerBackend>,
        bios_input: BiosProbeInput,
        lock_path: impl Into<PathBuf>,
    ) -> Self {
        Self::with_watchdog(nvapi, power, bios_input, OcSafetyWatchdog::new(lock_path))
    }

    /// Construct a controller with a pre-configured [`OcSafetyWatchdog`].
    pub fn with_watchdog(
        nvapi: Box<dyn NvApiBackend>,
        power: Box<dyn PowerBackend>,
        bios_input: BiosProbeInput,
        mut watchdog: OcSafetyWatchdog,
    ) -> Self {
        // Startup dirty-shutdown recovery: if `oc_active.lock` survived a crash/BSOD,
        // immediately force GPU clocks to stock 0 / 0 kHz before exposing the controller.
        if let Ok(Some(_recovered)) = watchdog.check_dirty_shutdown_on_startup() {
            if nvapi.is_available() {
                let _ = nvapi.set_p0_offsets(GpuOcConfig::stock());
            }
        }

        Self {
            nvapi,
            power,
            bios_input: Mutex::new(bios_input),
            watchdog: Mutex::new(watchdog),
            cached_limits: Mutex::new(None),
            pause_nvapi_on_battery: AtomicBool::new(true),
        }
    }

    /// Configure whether NVAPI telemetry polling pauses on DC battery when no game is active.
    pub fn set_pause_nvapi_on_battery(&self, pause: bool) {
        self.pause_nvapi_on_battery.store(pause, Ordering::Relaxed);
    }

    /// Update the BIOS / WMI probe inputs used by [`Self::get_bios_oc_report`].
    pub fn update_bios_probe_input(&self, input: BiosProbeInput) -> CoreResult<()> {
        let mut guard = self
            .bios_input
            .lock()
            .map_err(|_| CoreError::Internal("BIOS probe input mutex poisoned".to_string()))?;
        *guard = input;
        Ok(())
    }

    /// Update thermal guard thresholds at runtime.
    pub fn update_thermal_thresholds(
        &self,
        gpu_threshold_c: u8,
        cpu_threshold_c: u8,
        sustained_duration_secs: u64,
    ) -> CoreResult<()> {
        let mut wd = self.lock_watchdog()?;
        wd.update_thermal_thresholds(gpu_threshold_c, cpu_threshold_c, sustained_duration_secs);
        Ok(())
    }

    /// Returns the recovered lock payload if a dirty shutdown was detected at startup.
    pub fn dirty_shutdown_recovered(&self) -> Option<DirtyLockPayload> {
        self.watchdog
            .lock()
            .ok()
            .and_then(|wd| wd.dirty_shutdown_recovered().cloned())
    }

    /// Snapshot of currently accumulated safety alerts.
    pub fn alerts(&self) -> Vec<SafetyAlert> {
        self.watchdog
            .lock()
            .map(|wd| wd.alerts())
            .unwrap_or_default()
    }

    /// Drain all accumulated safety alerts.
    pub fn drain_alerts(&self) -> Vec<SafetyAlert> {
        self.watchdog
            .lock()
            .map(|mut wd| wd.drain_alerts())
            .unwrap_or_default()
    }

    /// Currently active GPU OC offsets tracked by the safety watchdog.
    pub fn active_gpu_oc(&self) -> GpuOcConfig {
        self.watchdog
            .lock()
            .map(|wd| wd.active_oc())
            .unwrap_or_else(|_| GpuOcConfig::stock())
    }

    /// Inspect current pending confirmation state (for UI countdown rendering).
    pub fn pending_oc_state(&self) -> Option<OcPendingState> {
        self.pending_oc_state_at(Instant::now())
    }

    /// Deterministic variant of [`Self::pending_oc_state`] for unit tests.
    pub fn pending_oc_state_at(&self, now: Instant) -> Option<OcPendingState> {
        self.watchdog
            .lock()
            .ok()
            .and_then(|wd| wd.pending_state_at(now))
    }

    /// Instant stock reset alias (`0` kHz Core and `0` kHz Memory, `numBaseVoltages == 0`).
    pub fn reset_to_stock(&self) -> CoreResult<()> {
        self.reset_gpu_oc()
    }

    /// Apply clamped GPU OC offsets and start the 15-second confirmation timer.
    pub fn preview_gpu_oc(&self, target: GpuOcConfig) -> CoreResult<OcPendingState> {
        self.preview_gpu_oc_at(Instant::now(), target)
    }

    /// Deterministic variant of [`Self::preview_gpu_oc`] with explicit `now` timestamp.
    pub fn preview_gpu_oc_at(
        &self,
        now: Instant,
        target: GpuOcConfig,
    ) -> CoreResult<OcPendingState> {
        let limits = self.resolve_effective_limits()?;
        let clamped = clamp_gpu_oc(target, Some(&limits));

        if clamped.is_stock() {
            self.reset_gpu_oc()?;
            let mut wd = self.lock_watchdog()?;
            return Ok(wd.commit_preview_at(now, GpuOcConfig::stock()));
        }

        if !self.nvapi.is_available() {
            return Err(CoreError::HardwareUnavailable(
                "NVIDIA NVAPI is unavailable; cannot apply GPU overclock".to_string(),
            ));
        }

        let prepared = {
            let mut wd = self.lock_watchdog()?;
            wd.prepare_preview(clamped, Some(&limits))?
        };

        if let Err(err) = self.nvapi.set_p0_offsets(prepared) {
            if let Ok(mut wd) = self.lock_watchdog() {
                wd.abort_apply();
            }
            return Err(err);
        }

        let mut wd = self.lock_watchdog()?;
        Ok(wd.commit_preview_at(now, prepared))
    }

    /// Confirm an active 15-second GPU OC preview and cancel the rollback timer.
    pub fn confirm_gpu_oc(&self) -> CoreResult<GpuOcConfig> {
        self.confirm_gpu_oc_at(Instant::now())
    }

    /// Deterministic variant of [`Self::confirm_gpu_oc`] with explicit `now` timestamp.
    pub fn confirm_gpu_oc_at(&self, now: Instant) -> CoreResult<GpuOcConfig> {
        let mut wd = self.lock_watchdog()?;
        wd.confirm_at(now)
    }

    /// Immediately cancel an unconfirmed preview and restore the previous confirmed baseline.
    pub fn cancel_pending_gpu_oc(&self) -> CoreResult<GpuOcConfig> {
        let revert_to = {
            let mut wd = self.lock_watchdog()?;
            wd.cancel_pending().ok_or(CoreError::OcNoPendingChange)?
        };

        if self.nvapi.is_available() {
            self.nvapi.set_p0_offsets(revert_to)?;
        }

        let mut wd = self.lock_watchdog()?;
        wd.record_reverted(revert_to)?;
        Ok(revert_to)
    }

    /// Poll the 15-second confirmation watchdog; automatically reverts GPU hardware if expired!
    pub fn poll_confirmation(&self) -> CoreResult<OcPollResult> {
        self.poll_confirmation_at(Instant::now())
    }

    /// Deterministic variant of [`Self::poll_confirmation`] with explicit `now` timestamp.
    pub fn poll_confirmation_at(&self, now: Instant) -> CoreResult<OcPollResult> {
        let result = {
            let mut wd = self.lock_watchdog()?;
            wd.poll_confirmation_at(now)
        };

        if let OcPollResult::TimedOutRevert { revert_to, .. } = result {
            if self.nvapi.is_available() {
                self.nvapi.set_p0_offsets(revert_to)?;
            }
            let mut wd = self.lock_watchdog()?;
            wd.record_reverted(revert_to)?;
        }

        Ok(result)
    }

    /// Evaluate the thermal emergency guard; if sustained high temp is reached while OC is active,
    /// immediately resets GPU clocks to stock `0 / 0` MHz and clears `oc_active.lock`!
    pub fn evaluate_thermal_guard(
        &self,
        cpu_temp_c: Option<f32>,
        gpu_temp_c: Option<f32>,
    ) -> CoreResult<ThermalGuardAction> {
        self.evaluate_thermal_guard_at(Instant::now(), cpu_temp_c, gpu_temp_c)
    }

    /// Deterministic variant of [`Self::evaluate_thermal_guard`] with explicit `now` timestamp.
    pub fn evaluate_thermal_guard_at(
        &self,
        now: Instant,
        cpu_temp_c: Option<f32>,
        gpu_temp_c: Option<f32>,
    ) -> CoreResult<ThermalGuardAction> {
        let action = {
            let mut wd = self.lock_watchdog()?;
            wd.evaluate_thermal_at(now, cpu_temp_c, gpu_temp_c)
        };

        if matches!(action, ThermalGuardAction::EmergencyRevert { .. }) {
            if self.nvapi.is_available() {
                self.nvapi.set_p0_offsets(GpuOcConfig::stock())?;
            }
            let mut wd = self.lock_watchdog()?;
            wd.record_stock_reset()?;
        }

        Ok(action)
    }

    /// Handle AC -> DC battery transitions: automatically resets any active GPU OC to stock `0 / 0`.
    ///
    /// Returns `true` if an active overclock was reset to stock.
    pub fn handle_power_source_change(&self, on_ac_power: bool) -> CoreResult<bool> {
        if on_ac_power {
            return Ok(false);
        }

        let should_reset = {
            let mut wd = self.lock_watchdog()?;
            wd.on_battery_transition()
        };

        if should_reset {
            if self.nvapi.is_available() {
                self.nvapi.set_p0_offsets(GpuOcConfig::stock())?;
            }
            let mut wd = self.lock_watchdog()?;
            wd.record_stock_reset()?;
        }

        Ok(should_reset)
    }

    fn lock_watchdog(&self) -> CoreResult<std::sync::MutexGuard<'_, OcSafetyWatchdog>> {
        self.watchdog
            .lock()
            .map_err(|_| CoreError::Internal("OC safety watchdog mutex poisoned".to_string()))
    }

    fn resolve_effective_limits(&self) -> CoreResult<GpuOcLimits> {
        if let Ok(guard) = self.cached_limits.lock() {
            if let Some(limits) = *guard {
                return Ok(limits);
            }
        }

        if !self.nvapi.is_available() {
            return Ok(GpuOcLimits::default());
        }

        let caps = self.probe_gpu()?;
        Ok(caps.limits)
    }
}

impl OverclockController for SystemOverclockController {
    fn probe_gpu(&self) -> CoreResult<GpuCapabilities> {
        if !self.nvapi.is_available() {
            return Ok(GpuCapabilities::default());
        }

        let info = self.nvapi.probe()?;
        let limits = effective_gpu_limits(info.driver_core_range_mhz, info.driver_mem_range_mhz);

        if let Ok(mut guard) = self.cached_limits.lock() {
            *guard = Some(limits);
        }

        Ok(GpuCapabilities {
            gpu_name: Some(info.gpu_name),
            nvapi_available: true,
            supports_oc: info.supports_oc,
            limits,
        })
    }

    fn read_gpu_metrics(&self, on_ac_power: bool, game_active: bool) -> CoreResult<GpuMetrics> {
        let active_oc = self.active_gpu_oc();

        if !self.nvapi.is_available() {
            return Ok(GpuMetrics {
                core_offset_mhz: active_oc.core_offset_mhz,
                mem_offset_mhz: active_oc.mem_offset_mhz,
                ..GpuMetrics::default()
            });
        }

        // Optimus D3cold battery guard: never wake the NVIDIA dGPU on DC battery when idle!
        let pause_on_battery = self.pause_nvapi_on_battery.load(Ordering::Relaxed);
        if (!on_ac_power && !game_active && pause_on_battery)
            || (self.nvapi.is_dgpu_sleeping() && !game_active)
        {
            return Ok(GpuMetrics {
                core_offset_mhz: active_oc.core_offset_mhz,
                mem_offset_mhz: active_oc.mem_offset_mhz,
                sleeping_d3cold: true,
                ..GpuMetrics::default()
            });
        }

        let sample = self.nvapi.read_telemetry()?;
        if sample.gpu_not_powered {
            return Ok(GpuMetrics {
                core_offset_mhz: active_oc.core_offset_mhz,
                mem_offset_mhz: active_oc.mem_offset_mhz,
                sleeping_d3cold: true,
                ..GpuMetrics::default()
            });
        }

        Ok(GpuMetrics {
            gpu_temp_c: sample.gpu_temp_c,
            core_clock_mhz: sample.core_clock_mhz,
            mem_clock_mhz: sample.mem_clock_mhz,
            core_utilization_percent: sample.core_utilization_percent,
            mem_utilization_percent: sample.mem_utilization_percent,
            power_draw_watts: sample.power_draw_watts,
            core_offset_mhz: sample.current_offsets.core_offset_mhz,
            mem_offset_mhz: sample.current_offsets.mem_offset_mhz,
            sleeping_d3cold: false,
        })
    }

    fn apply_gpu_oc(&self, config: GpuOcConfig) -> CoreResult<GpuOcConfig> {
        let limits = self.resolve_effective_limits()?;
        let clamped = clamp_gpu_oc(config, Some(&limits));

        if clamped.is_stock() {
            self.reset_gpu_oc()?;
            return Ok(GpuOcConfig::stock());
        }

        if !self.nvapi.is_available() {
            return Err(CoreError::HardwareUnavailable(
                "NVIDIA NVAPI is unavailable; cannot apply GPU overclock".to_string(),
            ));
        }

        let prepared = {
            let mut wd = self.lock_watchdog()?;
            wd.prepare_direct_apply(clamped, Some(&limits))?
        };

        if let Err(err) = self.nvapi.set_p0_offsets(prepared) {
            if let Ok(mut wd) = self.lock_watchdog() {
                wd.abort_apply();
            }
            return Err(err);
        }

        let mut wd = self.lock_watchdog()?;
        wd.commit_direct_apply(prepared)?;
        Ok(prepared)
    }

    fn reset_gpu_oc(&self) -> CoreResult<()> {
        if self.nvapi.is_available() {
            self.nvapi.set_p0_offsets(GpuOcConfig::stock())?;
        }
        let mut wd = self.lock_watchdog()?;
        wd.record_stock_reset()
    }

    fn get_bios_oc_report(&self) -> CoreResult<BiosOcReport> {
        let guard = self
            .bios_input
            .lock()
            .map_err(|_| CoreError::Internal("BIOS probe input mutex poisoned".to_string()))?;
        Ok(BiosOcAdvisor::build_report(&guard))
    }

    fn get_power_plan(&self) -> CoreResult<PowerPlanPreset> {
        self.power.get_power_plan()
    }

    fn set_power_plan(&self, plan: PowerPlanPreset) -> CoreResult<()> {
        self.power.set_power_plan(plan)
    }

    fn get_cpu_boost_mode(&self) -> CoreResult<PowerBoostMode> {
        self.power.get_cpu_boost_mode()
    }

    fn set_cpu_boost_mode(&self, mode: PowerBoostMode) -> CoreResult<()> {
        self.power.set_cpu_boost_mode(mode)
    }
}

impl Drop for SystemOverclockController {
    fn drop(&mut self) {
        // RAII safety net: always restore GPU clocks to 0 / 0 MHz stock and release
        // `oc_active.lock` if the controller is dropped while an overclock is active.
        let mut wd = self
            .watchdog
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if wd.needs_drop_reset() {
            if self.nvapi.is_available() {
                let _ = self.nvapi.set_p0_offsets(GpuOcConfig::stock());
            }
            let _ = wd.record_stock_reset();
        }
    }
}
