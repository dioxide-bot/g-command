//! Unified hardware backend composing live Windows controllers (`gcommand-wmi`,
//! `gcommand-rgb`, `gcommand-oc`, `gcommand-profiles`) with graceful per-subsystem
//! fallbacks and `--mock` / `GCOMMAND_MOCK=1` `MockHardwareSuite` mode.

use std::sync::Mutex;

use gcommand_core::{
    current_timestamp_ms, AppSettings, CoreError, CoreResult, GameWatcher, GpuOcConfig,
    HardwareBackend, MockHardwareSuite, OcConfirmationManager, OcPendingState, OcPollResult,
    OverclockController, RgbController, SafetyAlert, SafetyAlertKind, ThermalController,
    ThermalGuard, ThermalGuardAction,
};
use gcommand_oc::{query_system_ac_power, BiosProbeInput, SystemOverclockController};
use gcommand_profiles::ToolhelpGameWatcher;
use gcommand_rgb::open_rgb_controller;
use gcommand_wmi::WmiThermalController;

/// Live Windows hardware backend aggregating WMI thermal, USB HID RGB, NVAPI/Power OC,
/// and Toolhelp32 process watcher with per-subsystem graceful fallback.
pub struct LiveHardwareBackend {
    thermal: WmiThermalController,
    rgb: Box<dyn RgbController>,
    overclock: SystemOverclockController,
    watcher: ToolhelpGameWatcher,
    device_model: String,
    bios_version: String,
}

impl LiveHardwareBackend {
    /// Probe and assemble all live hardware controllers.
    ///
    /// If Dell AWCC WMI is absent (e.g. non-Dell PC), falls back to a read-only stub
    /// thermal controller rather than crashing so RGB, GPU OC, and diagnostics remain usable.
    pub fn detect() -> Self {
        let thermal =
            WmiThermalController::new().unwrap_or_else(|_| WmiThermalController::new_stub());
        let thermal_caps = thermal.probe_capabilities().unwrap_or_default();
        let device_model = thermal.device_model();
        let bios_version = thermal.bios_version();

        let tcc = thermal.get_tcc_config().unwrap_or_default();
        let memory_oc = thermal.get_memory_oc_status().unwrap_or_default();
        let wmi_bios_report = thermal.get_bios_oc_report().ok();
        let dcim_sysman_available = wmi_bios_report
            .as_ref()
            .is_some_and(|r| r.dcim_sysman_available);
        let dcim_overclock_enabled = wmi_bios_report.as_ref().and_then(|r| match r.status {
            gcommand_core::BiosOcStatus::Enabled => Some(true),
            gcommand_core::BiosOcStatus::LockedInBios => Some(false),
            _ => None,
        });

        let bios_input = BiosProbeInput {
            device_model: device_model.clone(),
            bios_version: bios_version.clone(),
            tcc,
            memory_oc,
            supports_g_mode: thermal_caps.supports_g_mode,
            dcim_sysman_available,
            dcim_overclock_enabled,
        };

        let overclock = SystemOverclockController::detect(bios_input);
        let rgb = open_rgb_controller(&device_model).unwrap_or_else(|_| {
            Box::new(gcommand_rgb::HidRgbController::new(
                gcommand_rgb::NullHidTransport,
                &device_model,
            ))
        });
        let watcher = ToolhelpGameWatcher::new();

        Self {
            thermal,
            rgb,
            overclock,
            watcher,
            device_model,
            bios_version,
        }
    }

    pub fn oc_controller(&self) -> &SystemOverclockController {
        &self.overclock
    }
}

impl HardwareBackend for LiveHardwareBackend {
    fn is_mock(&self) -> bool {
        false
    }

    fn device_model(&self) -> String {
        self.device_model.clone()
    }

    fn bios_version(&self) -> String {
        self.bios_version.clone()
    }

    fn is_on_ac_power(&self) -> bool {
        query_system_ac_power().unwrap_or(true)
    }

    fn thermal(&self) -> &dyn ThermalController {
        &self.thermal
    }

    fn rgb(&self) -> &dyn RgbController {
        self.rgb.as_ref()
    }

    fn overclock(&self) -> &dyn OverclockController {
        &self.overclock
    }

    fn game_watcher(&self) -> &dyn GameWatcher {
        &self.watcher
    }
}

/// Mock hardware suite augmented with the same 15-second OC confirmation timer and
/// sustained thermal guard used on live hardware.
pub struct ManagedMockBackend {
    suite: MockHardwareSuite,
    confirm: Mutex<OcConfirmationManager>,
    thermal_guard: Mutex<ThermalGuard>,
    active_oc: Mutex<GpuOcConfig>,
}

impl ManagedMockBackend {
    pub fn new() -> Self {
        Self {
            suite: MockHardwareSuite::new(),
            confirm: Mutex::new(OcConfirmationManager::default()),
            thermal_guard: Mutex::new(ThermalGuard::default()),
            active_oc: Mutex::new(GpuOcConfig::stock()),
        }
    }
}

impl Default for ManagedMockBackend {
    fn default() -> Self {
        Self::new()
    }
}

/// Unified runtime backend dispatching cleanly between Live Windows hardware and Mock Demo mode.
pub enum ManagedBackend {
    Live(Box<LiveHardwareBackend>),
    Mock(Box<ManagedMockBackend>),
}

impl ManagedBackend {
    /// Detect live hardware or initialize `MockHardwareSuite` when `use_mock` is true.
    pub fn init(use_mock: bool) -> Self {
        if use_mock {
            Self::Mock(Box::default())
        } else {
            Self::Live(Box::new(LiveHardwareBackend::detect()))
        }
    }

    /// Returns `true` if a stale `oc_active.lock` from a prior crash/BSOD was recovered on startup.
    pub fn dirty_shutdown_recovered(&self) -> bool {
        match self {
            Self::Live(live) => live.oc_controller().dirty_shutdown_recovered().is_some(),
            Self::Mock(_) => false,
        }
    }

    /// Drain safety alerts emitted by the OC watchdog (dirty-shutdown recovery, timeouts, etc.).
    pub fn drain_oc_alerts(&self) -> Vec<SafetyAlert> {
        match self {
            Self::Live(live) => live.oc_controller().drain_alerts(),
            Self::Mock(_) => Vec::new(),
        }
    }

    /// Synchronize runtime settings (thermal guard thresholds & battery NVAPI pause).
    pub fn apply_runtime_settings(&self, settings: &AppSettings) {
        match self {
            Self::Live(live) => {
                live.oc_controller()
                    .set_pause_nvapi_on_battery(settings.pause_nvapi_on_battery);
                let _ = live.oc_controller().update_thermal_thresholds(
                    settings.thermal_guard_gpu_c,
                    settings.thermal_guard_cpu_c,
                    settings.thermal_guard_duration_secs,
                );
            }
            Self::Mock(mock) => {
                if let Ok(mut guard) = mock.thermal_guard.lock() {
                    guard.update_thresholds(
                        settings.thermal_guard_gpu_c,
                        settings.thermal_guard_cpu_c,
                        settings.thermal_guard_duration_secs,
                    );
                }
            }
        }
    }

    /// Preview a clamped GPU OC change and start the 15-second confirmation countdown.
    pub fn preview_gpu_oc(&self, config: GpuOcConfig) -> CoreResult<OcPendingState> {
        match self {
            Self::Live(live) => live.oc_controller().preview_gpu_oc(config),
            Self::Mock(mock) => {
                let applied = mock.suite.apply_gpu_oc(config)?;
                if let Ok(mut oc) = mock.active_oc.lock() {
                    *oc = applied;
                }
                let mut mgr = mock
                    .confirm
                    .lock()
                    .map_err(|_| CoreError::Internal("mock confirm lock poisoned".into()))?;
                Ok(mgr.begin_preview(applied))
            }
        }
    }

    /// Confirm an active 15-second GPU OC preview and lock in the offsets.
    pub fn confirm_gpu_oc(&self) -> CoreResult<GpuOcConfig> {
        match self {
            Self::Live(live) => live.oc_controller().confirm_gpu_oc(),
            Self::Mock(mock) => {
                let mut mgr = mock
                    .confirm
                    .lock()
                    .map_err(|_| CoreError::Internal("mock confirm lock poisoned".into()))?;
                mgr.confirm()
            }
        }
    }

    /// Instant panic reset of GPU clocks back to stock `0 / 0` MHz.
    pub fn reset_gpu_oc_safe(&self) -> CoreResult<GpuOcConfig> {
        match self {
            Self::Live(live) => {
                live.oc_controller().reset_to_stock()?;
                Ok(GpuOcConfig::stock())
            }
            Self::Mock(mock) => {
                mock.suite.reset_gpu_oc()?;
                if let Ok(mut oc) = mock.active_oc.lock() {
                    *oc = GpuOcConfig::stock();
                }
                if let Ok(mut mgr) = mock.confirm.lock() {
                    mgr.reset_to_stock();
                }
                Ok(GpuOcConfig::stock())
            }
        }
    }

    /// Poll the 15-second OC confirmation timer; reverts hardware automatically on timeout.
    pub fn poll_oc_confirmation(&self) -> CoreResult<OcPollResult> {
        match self {
            Self::Live(live) => live.oc_controller().poll_confirmation(),
            Self::Mock(mock) => {
                let result = {
                    let mut mgr = mock
                        .confirm
                        .lock()
                        .map_err(|_| CoreError::Internal("mock confirm lock poisoned".into()))?;
                    mgr.poll()
                };
                if let OcPollResult::TimedOutRevert { revert_to, .. } = result {
                    let _ = mock.suite.apply_gpu_oc(revert_to);
                    if let Ok(mut oc) = mock.active_oc.lock() {
                        *oc = revert_to;
                    }
                }
                Ok(result)
            }
        }
    }

    /// Evaluate the sustained over-temperature emergency guard.
    pub fn evaluate_thermal_guard(
        &self,
        cpu_temp_c: Option<f32>,
        gpu_temp_c: Option<f32>,
    ) -> CoreResult<ThermalGuardAction> {
        match self {
            Self::Live(live) => live
                .oc_controller()
                .evaluate_thermal_guard(cpu_temp_c, gpu_temp_c),
            Self::Mock(mock) => {
                let oc_active = mock
                    .active_oc
                    .lock()
                    .map(|o| !o.is_stock())
                    .unwrap_or(false);
                let action = {
                    let mut guard = mock
                        .thermal_guard
                        .lock()
                        .map_err(|_| CoreError::Internal("mock thermal guard poisoned".into()))?;
                    guard.evaluate(cpu_temp_c, gpu_temp_c, oc_active)
                };
                if matches!(action, ThermalGuardAction::EmergencyRevert { .. }) {
                    let _ = mock.suite.reset_gpu_oc();
                    if let Ok(mut oc) = mock.active_oc.lock() {
                        *oc = GpuOcConfig::stock();
                    }
                    if let Ok(mut mgr) = mock.confirm.lock() {
                        mgr.reset_to_stock();
                    }
                }
                Ok(action)
            }
        }
    }

    /// Handle AC -> DC battery transitions (resets active GPU OC to stock on battery).
    pub fn handle_power_source_change(&self, on_ac_power: bool) -> CoreResult<Option<SafetyAlert>> {
        match self {
            Self::Live(live) => {
                let reset = live
                    .oc_controller()
                    .handle_power_source_change(on_ac_power)?;
                if reset {
                    Ok(Some(SafetyAlert {
                        kind: SafetyAlertKind::BatteryOcReset,
                        message: "Switched to DC battery power — GPU overclock automatically reset to stock 0 / 0 MHz.".to_string(),
                        timestamp_ms: current_timestamp_ms(),
                    }))
                } else {
                    Ok(None)
                }
            }
            Self::Mock(mock) => {
                if !on_ac_power {
                    let was_oc = mock
                        .active_oc
                        .lock()
                        .map(|o| !o.is_stock())
                        .unwrap_or(false);
                    if was_oc {
                        let _ = self.reset_gpu_oc_safe();
                        return Ok(Some(SafetyAlert {
                            kind: SafetyAlertKind::BatteryOcReset,
                            message: "Switched to DC battery power — GPU overclock automatically reset to stock 0 / 0 MHz.".to_string(),
                            timestamp_ms: current_timestamp_ms(),
                        }));
                    }
                }
                Ok(None)
            }
        }
    }

    /// Return currently pending 15-second OC confirmation state if any.
    pub fn pending_oc_state(&self) -> Option<OcPendingState> {
        match self {
            Self::Live(live) => live.oc_controller().pending_oc_state(),
            Self::Mock(mock) => mock
                .confirm
                .lock()
                .ok()
                .and_then(|mgr| mgr.pending_state_at(std::time::Instant::now())),
        }
    }

    /// Return currently active GPU OC offsets.
    pub fn active_gpu_oc(&self) -> GpuOcConfig {
        match self {
            Self::Live(live) => live.oc_controller().active_gpu_oc(),
            Self::Mock(mock) => mock
                .active_oc
                .lock()
                .map(|oc| *oc)
                .unwrap_or_else(|_| GpuOcConfig::stock()),
        }
    }
}

impl HardwareBackend for ManagedBackend {
    fn is_mock(&self) -> bool {
        match self {
            Self::Live(live) => live.is_mock(),
            Self::Mock(mock) => mock.suite.is_mock(),
        }
    }

    fn device_model(&self) -> String {
        match self {
            Self::Live(live) => live.device_model(),
            Self::Mock(mock) => mock.suite.device_model(),
        }
    }

    fn bios_version(&self) -> String {
        match self {
            Self::Live(live) => live.bios_version(),
            Self::Mock(mock) => mock.suite.bios_version(),
        }
    }

    fn is_on_ac_power(&self) -> bool {
        match self {
            Self::Live(live) => live.is_on_ac_power(),
            Self::Mock(mock) => mock.suite.is_on_ac_power(),
        }
    }

    fn thermal(&self) -> &dyn ThermalController {
        match self {
            Self::Live(live) => live.thermal(),
            Self::Mock(mock) => mock.suite.thermal(),
        }
    }

    fn rgb(&self) -> &dyn RgbController {
        match self {
            Self::Live(live) => live.rgb(),
            Self::Mock(mock) => mock.suite.rgb(),
        }
    }

    fn overclock(&self) -> &dyn OverclockController {
        match self {
            Self::Live(live) => live.overclock(),
            Self::Mock(mock) => mock.suite.overclock(),
        }
    }

    fn game_watcher(&self) -> &dyn GameWatcher {
        match self {
            Self::Live(live) => live.game_watcher(),
            Self::Mock(mock) => mock.suite.game_watcher(),
        }
    }
}
