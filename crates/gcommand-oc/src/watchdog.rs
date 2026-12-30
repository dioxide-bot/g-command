//! Multi-layer GPU overclock safety watchdog.
//!
//! Coordinates three independent protection layers from `gcommand-core::safety`:
//! 1. [`OcConfirmationManager`] — 15-second "Keep Changes?" auto-revert timer.
//! 2. [`DirtyShutdownLock`] — `oc_active.lock` crash/BSOD/TDR startup recovery.
//! 3. [`ThermalGuard`] — sustained over-temperature auto-revert to stock clocks.

use std::path::{Path, PathBuf};
use std::time::Instant;

use gcommand_core::error::CoreResult;
use gcommand_core::safety::{
    clamp_gpu_oc, DirtyLockPayload, DirtyShutdownLock, OcConfirmationManager, OcPollResult,
    ThermalGuard, ThermalGuardAction, OC_CONFIRM_TIMEOUT_SECS, THERMAL_GUARD_DEFAULT_CPU_C,
    THERMAL_GUARD_DEFAULT_DURATION_SECS, THERMAL_GUARD_DEFAULT_GPU_C,
};
use gcommand_core::types::{
    current_timestamp_ms, GpuOcConfig, GpuOcLimits, OcPendingState, SafetyAlert, SafetyAlertKind,
};

/// Stateful OC safety coordinator embedded inside [`crate::controller::SystemOverclockController`].
#[derive(Debug)]
pub struct OcSafetyWatchdog {
    confirmation: OcConfirmationManager,
    dirty_lock: DirtyShutdownLock,
    thermal_guard: ThermalGuard,
    active_oc: GpuOcConfig,
    dirty_shutdown_payload: Option<DirtyLockPayload>,
    alerts: Vec<SafetyAlert>,
}

impl OcSafetyWatchdog {
    /// Construct a watchdog backed by `lock_path` using default G-Command safety parameters
    /// (15s confirmation timeout, 87°C GPU / 98°C CPU sustained for 10s).
    pub fn new(lock_path: impl Into<PathBuf>) -> Self {
        Self::with_config(
            lock_path,
            OC_CONFIRM_TIMEOUT_SECS,
            THERMAL_GUARD_DEFAULT_GPU_C,
            THERMAL_GUARD_DEFAULT_CPU_C,
            THERMAL_GUARD_DEFAULT_DURATION_SECS,
        )
    }

    /// Construct a watchdog with custom safety thresholds (useful for settings & tests).
    pub fn with_config(
        lock_path: impl Into<PathBuf>,
        confirm_timeout_secs: u64,
        gpu_threshold_c: u8,
        cpu_threshold_c: u8,
        sustained_duration_secs: u64,
    ) -> Self {
        Self {
            confirmation: OcConfirmationManager::new(confirm_timeout_secs),
            dirty_lock: DirtyShutdownLock::new(lock_path),
            thermal_guard: ThermalGuard::new(
                gpu_threshold_c,
                cpu_threshold_c,
                sustained_duration_secs,
            ),
            active_oc: GpuOcConfig::stock(),
            dirty_shutdown_payload: None,
            alerts: Vec::new(),
        }
    }

    /// Lockfile path managed by this watchdog.
    pub fn lock_path(&self) -> &Path {
        self.dirty_lock.path()
    }

    /// Returns `true` if `oc_active.lock` currently exists on disk.
    pub fn is_dirty_lock_present(&self) -> bool {
        self.dirty_lock.is_locked()
    }

    /// Currently active GPU OC offsets believed to be applied on hardware.
    pub fn active_oc(&self) -> GpuOcConfig {
        self.active_oc
    }

    /// Last user-confirmed GPU OC baseline.
    pub fn confirmed_oc(&self) -> GpuOcConfig {
        self.confirmation.confirmed()
    }

    /// Payload recovered from a dirty shutdown on startup, if any.
    pub fn dirty_shutdown_recovered(&self) -> Option<&DirtyLockPayload> {
        self.dirty_shutdown_payload.as_ref()
    }

    /// Clone all accumulated safety alerts.
    pub fn alerts(&self) -> Vec<SafetyAlert> {
        self.alerts.clone()
    }

    /// Drain all accumulated safety alerts.
    pub fn drain_alerts(&mut self) -> Vec<SafetyAlert> {
        std::mem::take(&mut self.alerts)
    }

    /// Update thermal guard thresholds at runtime.
    pub fn update_thermal_thresholds(
        &mut self,
        gpu_threshold_c: u8,
        cpu_threshold_c: u8,
        sustained_duration_secs: u64,
    ) {
        self.thermal_guard.update_thresholds(
            gpu_threshold_c,
            cpu_threshold_c,
            sustained_duration_secs,
        );
    }

    /// Startup check: inspect and clear `oc_active.lock`.
    ///
    /// If the lockfile existed (previous crash/BSOD/TDR while OC was active), records a
    /// [`SafetyAlertKind::DirtyShutdownReset`] alert and returns `Some(payload)` so the
    /// controller forces an immediate `0 / 0` MHz stock reset on the GPU.
    pub fn check_dirty_shutdown_on_startup(&mut self) -> CoreResult<Option<DirtyLockPayload>> {
        let recovered = self.dirty_lock.check_and_clear_on_startup()?;
        if let Some(ref payload) = recovered {
            self.dirty_shutdown_payload = Some(payload.clone());
            self.active_oc = GpuOcConfig::stock();
            self.confirmation.reset_to_stock();
            self.thermal_guard.reset();
            self.push_alert(
                SafetyAlertKind::DirtyShutdownReset,
                format!(
                    "Previous session exited unexpectedly while GPU OC ({:+} MHz core, {:+} MHz mem) was active; clocks were reset to stock 0/0 MHz.",
                    payload.core_offset_mhz, payload.mem_offset_mhz
                ),
            );
        }
        Ok(recovered)
    }

    /// Acquire `oc_active.lock` before applying a direct (non-preview) OC change.
    pub fn prepare_direct_apply(
        &mut self,
        target: GpuOcConfig,
        limits: Option<&GpuOcLimits>,
    ) -> CoreResult<GpuOcConfig> {
        let clamped = clamp_gpu_oc(target, limits);
        self.dirty_lock.acquire(clamped)?;
        Ok(clamped)
    }

    /// Finalize state after hardware successfully applied `applied` directly.
    pub fn commit_direct_apply(&mut self, applied: GpuOcConfig) -> CoreResult<()> {
        self.active_oc = applied;
        if applied.is_stock() {
            self.confirmation.reset_to_stock();
            self.thermal_guard.reset();
            self.dirty_lock.release()?;
        }
        Ok(())
    }

    /// Roll back lockfile if hardware write failed while transitioning from stock.
    pub fn abort_apply(&mut self) {
        if self.active_oc.is_stock() {
            let _ = self.dirty_lock.release();
        }
    }

    /// Clamp `target`, acquire `oc_active.lock`, and prepare a 15-second confirmation preview.
    ///
    /// Call [`Self::commit_preview_at`] once the hardware write succeeds.
    pub fn prepare_preview(
        &mut self,
        target: GpuOcConfig,
        limits: Option<&GpuOcLimits>,
    ) -> CoreResult<GpuOcConfig> {
        let clamped = clamp_gpu_oc(target, limits);
        self.dirty_lock.acquire(clamped)?;
        Ok(clamped)
    }

    /// Record a preview as live on hardware at timestamp `now`.
    pub fn commit_preview_at(&mut self, now: Instant, applied: GpuOcConfig) -> OcPendingState {
        self.active_oc = applied;
        if applied.is_stock() {
            self.thermal_guard.reset();
        }
        self.confirmation.begin_preview_at(now, applied)
    }

    /// Confirm the currently pending GPU OC preview at timestamp `now`.
    pub fn confirm_at(&mut self, now: Instant) -> CoreResult<GpuOcConfig> {
        let confirmed = self.confirmation.confirm_at(now)?;
        self.active_oc = confirmed;
        if confirmed.is_stock() {
            self.dirty_lock.release()?;
        } else {
            self.dirty_lock.acquire(confirmed)?;
        }
        Ok(confirmed)
    }

    /// Cancel a pending preview and return the baseline configuration to re-apply to hardware.
    pub fn cancel_pending(&mut self) -> Option<GpuOcConfig> {
        self.confirmation.cancel_pending()
    }

    /// Inspect the pending confirmation countdown snapshot at `now`.
    pub fn pending_state_at(&self, now: Instant) -> Option<OcPendingState> {
        self.confirmation.pending_state_at(now)
    }

    /// Poll the 15-second confirmation timer at `now`.
    ///
    /// When [`OcPollResult::TimedOutRevert`] is returned, records an
    /// [`SafetyAlertKind::OcRevertedTimeout`] alert so the caller can immediately re-apply
    /// `revert_to` on hardware.
    pub fn poll_confirmation_at(&mut self, now: Instant) -> OcPollResult {
        let result = self.confirmation.poll_at(now);
        if let OcPollResult::TimedOutRevert {
            revert_to,
            expired_target,
        } = result
        {
            self.push_alert(
                SafetyAlertKind::OcRevertedTimeout,
                format!(
                    "Unconfirmed GPU OC ({:+} MHz core, {:+} MHz mem) timed out after {}s and was reverted to {:+}/{:+} MHz.",
                    expired_target.core_offset_mhz,
                    expired_target.mem_offset_mhz,
                    OC_CONFIRM_TIMEOUT_SECS,
                    revert_to.core_offset_mhz,
                    revert_to.mem_offset_mhz
                ),
            );
        }
        result
    }

    /// Sync active OC and dirty lock after a timeout/cancel revert succeeded on hardware.
    pub fn record_reverted(&mut self, reverted_to: GpuOcConfig) -> CoreResult<()> {
        self.active_oc = reverted_to;
        if reverted_to.is_stock() {
            self.thermal_guard.reset();
            self.dirty_lock.release()?;
        } else {
            self.dirty_lock.acquire(reverted_to)?;
        }
        Ok(())
    }

    /// Evaluate the thermal emergency guard at `now`.
    ///
    /// When [`ThermalGuardAction::EmergencyRevert`] triggers, pushes a
    /// [`SafetyAlertKind::ThermalThrottleGuard`] alert. The caller MUST immediately reset GPU
    /// clocks to `0 / 0` stock and invoke [`Self::record_stock_reset`].
    pub fn evaluate_thermal_at(
        &mut self,
        now: Instant,
        cpu_temp_c: Option<f32>,
        gpu_temp_c: Option<f32>,
    ) -> ThermalGuardAction {
        let oc_active = !self.active_oc.is_stock();
        let action = self
            .thermal_guard
            .evaluate_at(now, cpu_temp_c, gpu_temp_c, oc_active);

        if let ThermalGuardAction::EmergencyRevert { ref reason } = action {
            self.push_alert(
                SafetyAlertKind::ThermalThrottleGuard,
                format!("Thermal emergency auto-revert triggered: {reason}. GPU OC reset to stock 0/0 MHz."),
            );
        }
        action
    }

    /// Handle transition from AC power to DC battery.
    ///
    /// Returns `true` if a non-zero GPU OC was active and must be reset to stock.
    pub fn on_battery_transition(&mut self) -> bool {
        if self.active_oc.is_stock() {
            return false;
        }
        self.push_alert(
            SafetyAlertKind::BatteryOcReset,
            "AC adapter unplugged while GPU overclock was active; GPU clocks reset to stock 0/0 MHz."
                .to_string(),
        );
        true
    }

    /// Record that hardware clocks have been cleanly reset to stock `0 / 0` MHz.
    pub fn record_stock_reset(&mut self) -> CoreResult<()> {
        self.active_oc = GpuOcConfig::stock();
        self.confirmation.reset_to_stock();
        self.thermal_guard.reset();
        self.dirty_lock.release()
    }

    /// Returns `true` if Drop safety net should force a stock reset.
    pub fn needs_drop_reset(&self) -> bool {
        !self.active_oc.is_stock() || self.dirty_lock.is_locked()
    }

    fn push_alert(&mut self, kind: SafetyAlertKind, message: String) {
        self.alerts.push(SafetyAlert {
            kind,
            message,
            timestamp_ms: current_timestamp_ms(),
        });
    }
}
